//! The daemon and the bare command's one channel: a Unix socket.
//!
//! No state is written anywhere. Linux uses an abstract name — a name in
//! the kernel's namespace with no file behind it. macOS has no abstract
//! namespace, so the socket is a file under the user's private `$TMPDIR`
//! (mode 0600): the inode is the kernel's endpoint, empty, and only the
//! owner can connect. Either way binding is the single-instance gate (a
//! second bind gets EADDRINUSE) and connecting is the liveness probe.

use crate::config::Config;
use crate::render::{Field, Route, Style};
use crate::status::{self, Status};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the daemon keeps: every session's line and, inside it, one line
/// per subagent of the session ("" is the conversation's own), the ids of
/// the routes allowed to move a line, the configuration a read renders
/// with, and the gateway's state for the line a session shows before its
/// first request. A route earns its line by showing a reply or failing; a
/// quiet success (a non-streamed helper call) never touches it.
pub struct State {
    pub sessions: HashMap<String, HashMap<String, Session>>,
    /// The last configuration read — a read that catches config.toml
    /// mid-edit keeps drawing with the last good one.
    pub cfg: Arc<Config>,
    /// The gateway's usage, read once for the first session that asks and
    /// again for each session after; never polled. None until a read
    /// answers.
    pub status: Option<Status>,
    /// Sessions already given their one read, so a session that stays
    /// idle doesn't ask again every second.
    pub read: HashSet<String>,
    /// A read is out: another session asking joins it rather than
    /// starting a second.
    pub reading: bool,
}

/// One session's line and the routes that may update it while they run.
#[derive(Default)]
pub struct Session {
    /// The route the line renders, as it last came; None until one showed
    /// a reply or failed.
    pub route: Option<Route>,
    /// The last route of this session that finished (`done`/`dropped`):
    /// the counted tokens and total a running request's line borrows
    /// while it streams, so the finished figures stay up until the new
    /// request's own replace them. Memory only.
    pub last_done: Option<Route>,
    /// Route ids that have shown a reply or a failure; theirs are the
    /// only lines — and the only retry lines — the session displays.
    pub shown: HashSet<String>,
}

/// Per-user, so two accounts on one machine never meet. `MAGPIE_STATUS_SOCKET`
/// overrides the name — a test's own endpoint, so it never meets a live
/// daemon on the same machine.
fn name() -> String {
    if let Ok(x) = std::env::var("MAGPIE_STATUS_SOCKET")
        && !x.is_empty()
    {
        return x;
    }
    format!("magpie-status-{}", crate::config::uid())
}

#[cfg(target_os = "linux")]
fn addr() -> std::io::Result<SocketAddr> {
    use std::os::linux::net::SocketAddrExt;
    SocketAddr::from_abstract_name(name().as_bytes())
}

/// The socket file on macOS: the user's own `$TMPDIR` (a 0700 directory
/// under /var/folders), so no other account can reach it.
#[cfg(target_os = "macos")]
fn socket_path() -> std::path::PathBuf {
    let dir = std::env::var_os("TMPDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
    dir.join(format!("{}.sock", name()))
}

#[cfg(target_os = "macos")]
fn addr() -> std::io::Result<SocketAddr> {
    use std::os::unix::net::SocketAddr;
    SocketAddr::from_pathname(socket_path())
}

/// A bound endpoint, kept for the daemon's life. On macOS the lock file
/// is what makes binding exclusive: a stale socket file can't be told
/// from a live one by its existence, but an flock held by a live process
/// can, and the kernel drops it when that process dies.
pub struct Endpoint {
    listener: UnixListener,
    _lock: Option<std::fs::File>,
}

/// Bind the name. Err(AddrInUse) means another daemon holds it.
pub fn serve() -> std::io::Result<Endpoint> {
    #[cfg(target_os = "linux")]
    {
        // the abstract bind is the exclusive gate: atomic, and it goes
        // with the process, so there is no stale name to clean up
        Ok(Endpoint {
            listener: UnixListener::bind_addr(&addr()?)?,
            _lock: None,
        })
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::PermissionsExt;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(lock_path())?;
        if !flock_exclusive(&lock) {
            return Err(std::io::Error::from(std::io::ErrorKind::AddrInUse));
        }
        // holding the flock means no other daemon is alive: any socket
        // file here is a dead one's, and only we may replace it
        let _ = std::fs::remove_file(socket_path());
        let listener = UnixListener::bind_addr(&addr()?)?;
        let _ = std::fs::set_permissions(socket_path(), std::fs::Permissions::from_mode(0o600));
        Ok(Endpoint {
            listener,
            _lock: Some(lock),
        })
    }
}

/// Answer one request per connection: `S <session> [F <fields>]` → the
/// session's own line, `A <session> <agent> [F <fields>]` → one subagent's
/// line (empty when none), `P` → the pid, `L` → the log ring, `Q` → the
/// pid, then exit. An `F` clause names the fields to show,
/// comma-separated, as their bare values joined by single spaces — the
/// shape a status line that lays each field out as its own item asks
/// for; without it the line is the whole dressed one. Only this user's
/// processes are answered. Each connection has its own thread: a
/// session's first ask may wait on the gateway's state, and the status
/// line's next call must not queue behind it.
pub fn spawn_server(endpoint: Endpoint, state: Arc<Mutex<State>>) {
    let Endpoint {
        listener,
        _lock: lock,
    } = endpoint;
    std::thread::spawn(move || {
        let _lock = lock;
        for conn in listener.incoming() {
            let Ok(conn) = conn else { continue };
            if peer_uid(&conn) != Some(crate::config::uid()) {
                continue;
            }
            let state = Arc::clone(&state);
            std::thread::spawn(move || answer(conn, &state));
        }
    });
}

/// One connection's whole exchange.
fn answer(conn: UnixStream, state: &Arc<Mutex<State>>) {
    let _ = conn.set_read_timeout(Some(Duration::from_secs(1)));
    let mut line = String::new();
    {
        let mut r = BufReader::new(&conn);
        if r.read_line(&mut line).is_err() {
            return;
        }
    }
    let mut reply = String::new();
    let mut quit = false;
    let mut cmd = line.trim_end().splitn(3, ' ');
    match (cmd.next(), cmd.next(), cmd.next()) {
        (Some("S"), Some(session), rest) => {
            // the rest is one clause: `F <fields>`, or nothing
            let fields = rest
                .unwrap_or_default()
                .strip_prefix("F ")
                .filter(|f| !f.is_empty());
            reply = line_for(state, session, "", fields);
        }
        (Some("A"), Some(session), Some(rest)) => {
            // the rest is the agent's id, then an optional `F <fields>`
            // — split at the last ` F `, so a template's own spaces
            // (and an ` F ` inside one) stay the template's
            let (agent, fields) = rest
                .rsplit_once(" F ")
                .map(|(a, f)| (a, Some(f)))
                .unwrap_or((rest, None));
            reply = line_for(state, session, agent, fields);
        }
        (Some("P"), _, _) => reply = std::process::id().to_string(),
        (Some("Q"), _, _) => {
            reply = std::process::id().to_string();
            quit = true;
        }
        (Some("L"), _, _) => reply = crate::logging::recent().join("\n"),
        _ => {}
    }
    let mut conn = conn;
    let _ = conn.write_all(reply.as_bytes());
    let _ = conn.write_all(b"\n");
    let _ = conn.flush();
    if quit {
        // the SSE thread is blocked in its read; nothing is half-written
        // that matters, and the endpoint goes with the process (Linux) or
        // is removed here (macOS)
        cleanup();
        std::process::exit(0);
    }
}

/// How long the first ask of a session waits for the gateway's state: a
/// second under the read's own budget (`status::WITHIN`, 5 s), so the
/// line that comes back is the read's answer rather than a timeout's.
/// The bare command's socket read must outlast this (it does, at 6 s),
/// and ccline's own budget must outlast that.
const FIRST_WAIT: Duration = Duration::from_secs(4);

/// A session's line (`agent` "") or one of its subagent's: the route's,
/// or the placeholder. A session with no line yet gets the gateway's
/// state read for it — once, here, and never again for that session, so
/// the greeting is a reading rather than a poll. The first ask waits up
/// to `FIRST_WAIT` for it; a later session's ask takes what the daemon
/// holds and refreshes it in the background. A subagent's line has no
/// placeholder of its own: with no request of its own yet it is empty,
/// and its fields are dressed by the `[subagent]` style. A placeholder
/// that names no variable is its own text and reads nothing.
///
/// `fields` (Some) narrows the answer. A bare name list reads those
/// fields dressed as the style dresses them on the whole line — each
/// its `[style.<field>]` prefix and suffix around its value — with
/// nothing between them: a separator is the user's to word (a prefix,
/// a suffix, a template), never one the join adds; `placeholder` in
/// the list is the session's greeting, answered while the session has
/// no line and empty once it has one. A template —
/// `{provider}/{model}` — reads exactly as written, each `{field}` its
/// bare value (the template is its own wording, the style keeps out
/// of it); the gateway's own numbers ({1d} … {90d}, `{placeholder}`)
/// are filled from the same read the greeting takes, whether or not
/// the session has a line.
fn line_for(state: &Arc<Mutex<State>>, session: &str, agent: &str, fields: Option<&str>) -> String {
    let template = fields.and_then(parse_template);
    let bare_names = fields.map(parse_fields).filter(|l| !l.is_empty());
    let is_template = template.is_some();
    // the text left to fill with the gateway's own numbers, when the
    // selection names any: a line's template with windows in it, or the
    // greeting itself
    let mut usage_text = None;
    let placeholder = {
        let st = state.lock().unwrap();
        if let Some((route, finished)) = st
            .sessions
            .get(session)
            .and_then(|m| m.get(agent))
            .and_then(|s| s.route.as_ref().map(|r| (r, s.last_done.as_ref())))
        {
            match (&template, &bare_names) {
                // a template reads exactly as written, each `{field}` its
                // bare value, nothing between them left out. The usage
                // windows ({1d} … {90d}) and {placeholder} are the
                // gateway's own numbers, not the route's: a template that
                // names one falls to the tail below for them, line or no
                // line; a template that names none is its answer here
                (Some(t), _) => {
                    let text = render_template(t, route, st.cfg.error_max_chars, finished);
                    if names_usage(&text) {
                        usage_text = Some(text);
                        String::new() // filled by the tail below
                    } else {
                        text
                    }
                }
                // a plain list reads each named field dressed as the
                // style dresses it on the whole line, single-space
                // joined; the greeting in it is only what a session with
                // no line yet reads
                (None, Some(list)) => {
                    let style = if agent.is_empty() {
                        &st.cfg.style
                    } else {
                        &st.cfg.subagent
                    };
                    join_fields(list, route, st.cfg.error_max_chars, style, finished)
                }
                (None, None) => {
                    let style = if agent.is_empty() {
                        &st.cfg.style
                    } else {
                        &st.cfg.subagent
                    };
                    route.line(st.cfg.error_max_chars, style, finished)
                }
            }
        } else if !agent.is_empty() {
            return String::new();
        } else {
            // no line yet: a selection is answered with its greeting
            // alone, so one that names no placeholder is empty here — a
            // plain list or a template alike (the placeholder is a
            // variable like any other, and a session with no line has
            // only that to say)
            let names_greeting = match (&bare_names, &template) {
                (Some(list), _) => list.contains(&Field::Placeholder),
                (None, Some(t)) => names_usage(t),
                (None, None) => true, // no narrowing: the dressed line greets
            };
            if !names_greeting {
                return String::new();
            }
            st.cfg.placeholder().to_string()
        }
    };
    // a line's template that names the gateway's own numbers takes the
    // same read the greeting does
    let placeholder = usage_text.take().unwrap_or(placeholder);
    if !status::wants(&placeholder) && !placeholder.contains("{placeholder}") {
        return placeholder;
    }
    // this session's one read, unless one is already out: a session
    // that asked while another's read was out is not marked read, so
    // its next ask (a second later) takes the landed state. Only the
    // daemon's first ask waits; after that a read is refreshed in the
    // background and the line shows what the daemon holds.
    let mut wait = None;
    {
        let mut st = state.lock().unwrap();
        let first = st.status.is_none();
        if !st.reading && st.read.insert(session.to_string()) {
            let (tx, rx) = std::sync::mpsc::channel();
            st.reading = true;
            let cfg = Arc::clone(&st.cfg);
            let state = Arc::clone(state);
            std::thread::spawn(move || {
                let status = status::fetch(&cfg.base_url, &cfg.key);
                let mut st = state.lock().unwrap();
                st.status = Some(status);
                st.reading = false;
                // the waiter may be gone; the read stands either way
                let _ = tx.send(());
            });
            if first {
                wait = Some(rx);
            }
        }
    }
    if let Some(rx) = wait {
        let _ = rx.recv_timeout(FIRST_WAIT);
    }
    // the greeting keeps its own shape — segments dropped whole when
    // their window went unanswered — while a `fields` template keeps
    // every word of its own
    let st = state.lock().unwrap();
    let status = st.status.as_ref();
    match is_template {
        true => status::render_template(&placeholder, status),
        false => status::render(&placeholder, status),
    }
}

/// A selection's text: each showing field's value dressed as the style
/// dresses it on the whole line — its `[style.<field>]` prefix and
/// suffix around it — concatenated with nothing between them: the
/// separator is the user's to put in a prefix or suffix (or a
/// template's own characters), never one the join adds. A field that
/// isn't showing drops out (dressing and all, as on the whole line),
/// an unknown name never got in, and the placeholder is not a route's
/// field to join.
fn join_fields(
    list: &[Field],
    route: &Route,
    error_max_chars: usize,
    style: &Style,
    finished: Option<&Route>,
) -> String {
    list.iter()
        .filter(|f| !matches!(f, Field::Placeholder))
        .filter_map(|f| {
            route
                .value(*f, error_max_chars, finished)
                .map(|v| style.wrap(*f, &v))
        })
        .collect::<String>()
}

/// A template selection — `{provider}/{model}` — when the clause reads
/// as one: a `{field}` in it, in braces. A bare name list (`phase,bytes`)
/// is not a template; None.
fn parse_template(clause: &str) -> Option<&str> {
    let open = clause.find('{')?;
    clause[open..].contains('}').then_some(clause)
}

/// A template's text: each `{field}` the field's bare value, and every
/// other character as written. A field that isn't showing makes its
/// variable empty (the words around it stay), so `{provider}/{model}`
/// with no model reads `anthropic/`; an unknown name stays written,
/// `{nope}` visibly wrong. The usage windows ({1d} … {90d}) and
/// `{placeholder}` are the gateway's own numbers, not the route's:
/// they are left for `fill_usage`, beside this function.
fn render_template(
    t: &str,
    route: &Route,
    error_max_chars: usize,
    finished: Option<&Route>,
) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some(open) = rest.find('{') {
        let Some(rel) = rest[open..].find('}') else {
            out.push_str(rest);
            return out;
        };
        let close = open + rel;
        out.push_str(&rest[..open]);
        let name = &rest[open + 1..close];
        match parse_field(name) {
            Some(Field::Placeholder) => out.push_str("{placeholder}"), // fill_usage's
            Some(field) => out.push_str(
                &route
                    .value(field, error_max_chars, finished)
                    .unwrap_or_default(),
            ),
            None => out.push_str(&rest[open..=close]),
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Whether a template names the gateway's own numbers — a usage window
/// ({1d} … {90d}) or the placeholder, which is read from them.
fn names_usage(t: &str) -> bool {
    ["{1d}", "{7d}", "{30d}", "{60d}", "{90d}", "{placeholder}"]
        .iter()
        .any(|v| t.contains(v))
}

/// The fields a plain list names, in its order; a name that isn't a
/// field is dropped. An empty clause reads as none.
fn parse_fields(list: &str) -> Vec<Field> {
    list.split(',')
        .filter_map(|name| parse_field(name.trim()))
        .collect()
}

/// One field by its config name, None for a name that isn't one.
fn parse_field(name: &str) -> Option<Field> {
    match name {
        "phase" => Some(Field::Phase),
        "kind" => Some(Field::Kind),
        "provider" => Some(Field::Provider),
        "model" => Some(Field::Model),
        "bytes" => Some(Field::Bytes),
        "tok" => Some(Field::Tok),
        "attempt" => Some(Field::Attempt),
        "fallback" => Some(Field::Fallback),
        "ttft" => Some(Field::Ttft),
        "tps" => Some(Field::Tps),
        "total" => Some(Field::Total),
        "error" => Some(Field::Error),
        "account" => Some(Field::Account),
        "seatUser" => Some(Field::SeatUser),
        "wire" => Some(Field::Wire),
        "upstream" => Some(Field::Upstream),
        "effort" => Some(Field::Effort),
        "tier" => Some(Field::Tier),
        "restWhy" => Some(Field::RestWhy),
        "restUntil" => Some(Field::RestUntil),
        "inTok" => Some(Field::InTok),
        "outTok" => Some(Field::OutTok),
        "cacheRead" => Some(Field::CacheRead),
        "cacheWrite" => Some(Field::CacheWrite),
        "group" => Some(Field::Group),
        "rule" => Some(Field::Rule),
        "client" => Some(Field::Client),
        "placeholder" => Some(Field::Placeholder),
        _ => None,
    }
}

/// Remove the socket file on the way out (macOS only; a no-op on Linux,
/// where the abstract name goes with the process).
pub fn cleanup() {
    #[cfg(target_os = "macos")]
    let _ = std::fs::remove_file(socket_path());
}

#[cfg(target_os = "macos")]
fn lock_path() -> std::path::PathBuf {
    socket_path().with_extension("lock")
}

#[cfg(target_os = "macos")]
fn flock_exclusive(f: &std::fs::File) -> bool {
    unsafe extern "C" {
        fn flock(fd: i32, op: i32) -> i32;
    }
    const LOCK_EX: i32 = 2;
    const LOCK_NB: i32 = 4;
    // SAFETY: flock takes an open fd and a flag word; f is open and lives
    // as long as the returned guard.
    unsafe { flock(f.as_raw_fd(), LOCK_EX | LOCK_NB) == 0 }
}

/// One request, one answer read to the daemon's close. None when the
/// daemon isn't there. The read must outlast the daemon's `FIRST_WAIT`
/// (4 s), or a waiting daemon's answer would be cut off and the status
/// item left blank instead of showing the placeholder.
fn request(cmd: &str) -> Option<String> {
    let mut c = UnixStream::connect_addr(&addr().ok()?).ok()?;
    c.set_read_timeout(Some(Duration::from_secs(6))).ok()?;
    c.write_all(cmd.as_bytes()).ok()?;
    c.write_all(b"\n").ok()?;
    let mut out = String::new();
    BufReader::new(c).read_to_string(&mut out).ok()?;
    Some(out.trim_end_matches('\n').to_string())
}

/// The bare command's whole read: its session's line. None when the
/// daemon is gone or knows nothing of the session.
pub fn line(session: &str) -> Option<String> {
    let text = request(&format!("S {session}"))?;
    (!text.is_empty()).then_some(text)
}

/// The bare command's read narrowed to fields: their dressed values,
/// concatenated with nothing between them. None when the daemon is
/// gone or nothing of the selection is to say (no line yet, a field
/// that isn't showing).
pub fn fields_line(session: &str, fields: &str) -> Option<String> {
    let text = request(&format!("S {session} F {fields}"))?;
    (!text.is_empty()).then_some(text)
}

/// One subagent's line of a session. None when the daemon is gone or the
/// subagent has had no request of its own yet.
pub fn agent_line(session: &str, agent: &str) -> Option<String> {
    let text = request(&format!("A {session} {agent}"))?;
    (!text.is_empty()).then_some(text)
}

/// One subagent's line narrowed to fields: their dressed values,
/// concatenated with nothing between them. None as `agent_line`.
pub fn agent_fields_line(session: &str, agent: &str, fields: &str) -> Option<String> {
    let text = request(&format!("A {session} {agent} F {fields}"))?;
    (!text.is_empty()).then_some(text)
}

pub fn pid() -> Option<u32> {
    request("P")?.trim().parse().ok()
}

pub fn is_running() -> bool {
    pid().is_some()
}

/// The daemon's in-memory log ring, oldest first.
pub fn logs() -> Option<String> {
    request("L")
}

/// Ask the daemon to exit, then wait for its endpoint to go. True when
/// it is gone (or never was).
pub fn stop() -> bool {
    if request("Q").is_none() {
        return true;
    }
    for _ in 0..20 {
        if !is_running() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    false
}

unsafe extern "C" {
    fn getsockopt(
        fd: i32,
        level: i32,
        optname: i32,
        optval: *mut std::ffi::c_void,
        optlen: *mut u32,
    ) -> i32;
}

/// The uid at the other end of a connection. Linux answers SO_PEERCRED
/// with a ucred {pid, uid, gid}; macOS answers LOCAL_PEERCRED with an
/// xucred whose cr_uid is the second word. std's peer_cred is still
/// unstable, and each is one getsockopt.
#[cfg(target_os = "linux")]
fn peer_uid(s: &UnixStream) -> Option<u32> {
    #[repr(C)]
    struct UCred {
        pid: i32,
        uid: u32,
        gid: u32,
    }
    const SOL_SOCKET: i32 = 1;
    const SO_PEERCRED: i32 = 17;
    let mut c = UCred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<UCred>() as u32;
    let rc = unsafe {
        getsockopt(
            s.as_raw_fd(),
            SOL_SOCKET,
            SO_PEERCRED,
            &mut c as *mut _ as *mut std::ffi::c_void,
            &mut len,
        )
    };
    (rc == 0).then_some(c.uid)
}

#[cfg(target_os = "macos")]
fn peer_uid(s: &UnixStream) -> Option<u32> {
    // <sys/ucred.h>: struct xucred { u_int cr_version; uid_t cr_uid;
    // short cr_ngroups; gid_t cr_groups[NGROUPS_MAX=16]; }
    #[repr(C)]
    struct XUCred {
        version: u32,
        uid: u32,
        ngroups: i16,
        groups: [u32; 16],
    }
    const SOL_LOCAL: i32 = 0;
    const LOCAL_PEERCRED: i32 = 0x001;
    let mut c = XUCred {
        version: 0,
        uid: 0,
        ngroups: 0,
        groups: [0; 16],
    };
    let mut len = std::mem::size_of::<XUCred>() as u32;
    let rc = unsafe {
        getsockopt(
            s.as_raw_fd(),
            SOL_LOCAL,
            LOCAL_PEERCRED,
            &mut c as *mut _ as *mut std::ffi::c_void,
            &mut len,
        )
    };
    (rc == 0).then_some(c.uid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Style;

    /// The whole channel over a real socket: bind, serve, query a line, a
    /// pid and the log ring, then stop. Runs on every target's native
    /// runner, so the macOS `$TMPDIR` file and its flock gate are tested
    /// where they exist.
    #[test]
    fn the_channel_round_trips() {
        // a per-test name, so a daemon on this machine is never touched
        let dir = std::env::temp_dir().join(format!("ms-ipc-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let name = format!("ms-ipc-test-{}", std::process::id());
        // SAFETY: this test owns the name and runs before anything reads it;
        // no other test in this binary touches the socket name.
        unsafe { std::env::set_var("MAGPIE_STATUS_SOCKET", &name) };
        #[cfg(target_os = "macos")]
        // SAFETY: as above; only this test reads TMPDIR in-process.
        unsafe {
            std::env::set_var("TMPDIR", &dir)
        };
        let endpoint = serve().unwrap();
        let main = Session {
            route: Some(Route {
                phase: "responding".into(),
                provider: "p".into(),
                model: "m".into(),
                bytes: 123,
                est_tok: 50,
                ..Default::default()
            }),
            ..Default::default()
        };
        let sub = Session {
            route: Some(Route {
                phase: "done".into(),
                bytes: 456,
                ..Default::default()
            }),
            ..Default::default()
        };
        let state = Arc::new(Mutex::new(State {
            sessions: HashMap::from([(
                "s1".to_string(),
                HashMap::from([("".to_string(), main), ("a1".to_string(), sub)]),
            )]),
            cfg: Arc::new(crate::config::Config {
                base_url: "https://gw.example/magpie".into(),
                key: "k".into(),
                error_max_chars: 0,
                style: Style {
                    placeholder: Some("idle".into()),
                    ..Style::default()
                },
                subagent: Style::subagent(),
            }),
            status: None,
            read: HashSet::new(),
            reading: false,
        }));
        spawn_server(endpoint, state);

        let expected = format!(
            "responding: p/m {} 123 B ≈ 50 tok",
            crate::render::ICON_BYTES
        );
        assert_eq!(line("s1").as_deref(), Some(expected.as_str()));
        // a subagent's line is its own, in the subagent style; one with
        // no request yet has nothing at all — no placeholder, no read
        assert_eq!(
            agent_line("s1", "a1").as_deref(),
            Some(format!("done {} 456 B", crate::render::ICON_BYTES).as_str())
        );
        assert_eq!(agent_line("s1", "a2"), None);
        // no request yet: the placeholder as the state was last read. This
        // template names no variable, so it is its own text whatever the
        // read answered (it goes to gw.example and fails here).
        assert_eq!(line("nope").as_deref(), Some("idle"));
        // a selection reads each named field dressed as the style
        // dresses it on the whole line — the shipped parts around the
        // values, concatenated with nothing between them (a separator
        // is the user's to word, never the join's). A field that isn't
        // showing drops from the join, dressing and all.
        assert_eq!(
            fields_line("s1", "phase,provider,model,bytes,tok").as_deref(),
            Some(
                format!(
                    "responding: p/m {} 123 B ≈ 50 tok",
                    crate::render::ICON_BYTES
                )
                .as_str()
            )
        );
        // attempt (1) and total (no ms) aren't showing: dropped, not
        // zeroed
        assert_eq!(fields_line("s1", "attempt,total").as_deref(), None);
        // a template reads exactly as written, each {field} its value —
        // the way to word a pair as one id
        assert_eq!(
            fields_line("s1", "{provider}/{model}").as_deref(),
            Some("p/m")
        );
        assert_eq!(
            fields_line("s1", "{phase}: {provider}/{model} ({bytes})").as_deref(),
            Some("responding: p/m (123 B)")
        );
        // a field that isn't showing makes its variable empty; the
        // words around it stay
        assert_eq!(
            fields_line("s1", "{model} [{total}]").as_deref(),
            Some("m []")
        );
        // an unknown name stays written, visibly wrong
        assert_eq!(fields_line("s1", "{nope}").as_deref(), Some("{nope}"));
        // attempt (1) and total (no ms) aren't showing: dropped, not
        // zeroed
        assert_eq!(fields_line("s1", "attempt,total").as_deref(), None);
        // the placeholder in a selection is the greeting: with a line, it
        // reads as nothing extra (the route's fields answer); without
        // one, it is the whole answer — a plain list and a template
        // alike
        assert_eq!(
            fields_line("s1", "placeholder,phase").as_deref(),
            Some("responding")
        );
        // {placeholder} is the greeting's rendered text, whole: the
        // read fails here (gw.example), so the template's own literal
        // words are all it reads
        assert_eq!(
            fields_line("s1", "{placeholder} {phase}").as_deref(),
            Some("magpie responding")
        );
        assert_eq!(fields_line("nope", "placeholder").as_deref(), Some("idle"));
        assert_eq!(
            fields_line("nope", "{placeholder}").as_deref(),
            Some("idle")
        );
        // a selection that names no placeholder answers nothing for a
        // session with no line
        assert_eq!(fields_line("nope", "phase").as_deref(), None);
        assert_eq!(fields_line("nope", "{phase}").as_deref(), None);
        // a subagent's selection is its own line's fields, dressed by
        // the subagent style its line takes
        assert_eq!(
            agent_fields_line("s1", "a1", "phase,bytes").as_deref(),
            Some(format!("done {} 456 B", crate::render::ICON_BYTES).as_str())
        );
        assert_eq!(
            agent_fields_line("s1", "a1", "{phase} ({bytes})").as_deref(),
            Some("done (456 B)")
        );
        assert_eq!(agent_fields_line("s1", "a2", "phase"), None);
        assert!(pid().is_some());
        assert!(logs().is_some());
        // stop() is not exercised here: it ends the process, and in a test
        // that process is the harness. The smoke run covers it.

        #[cfg(target_os = "macos")]
        {
            cleanup();
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
