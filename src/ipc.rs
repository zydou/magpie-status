//! The daemon and the bare command's one channel: an abstract Unix socket.
//!
//! No path, no file: the name lives in the kernel's abstract namespace and
//! goes with the process that bound it. Binding is the single-instance
//! gate (a second bind gets EADDRINUSE), connecting is the liveness probe,
//! and the state never leaves memory — there is nothing on disk to read,
//! write, or clean up.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the daemon keeps: every session's line, and when the feed last
/// said anything (the 15 s heartbeat counts, so a healthy stream is never
/// stale). A query older than `stale_after_s` answers empty: the gateway
/// has been unreachable and nothing stays on the bar from a turn already
/// over.
pub struct State {
    pub sessions: HashMap<String, String>,
    pub last_heard: Instant,
    pub stale_after_s: u64,
}

/// Per-user, so two accounts on one machine never meet.
fn socket_name() -> String {
    format!("magpie-status-{}", crate::config::uid())
}

fn addr() -> std::io::Result<SocketAddr> {
    SocketAddr::from_abstract_name(socket_name().as_bytes())
}

/// Bind the name. Err(AddrInUse) means another daemon holds it.
pub fn serve() -> std::io::Result<UnixListener> {
    UnixListener::bind_addr(&addr()?)
}

/// Answer one request per connection: `S <session>` → the line (empty
/// when none or stale), `P` → the pid, `Q` → the pid, then exit. Only
/// this user's processes are answered (SO_PEERCRED).
pub fn spawn_server(listener: UnixListener, state: Arc<Mutex<State>>) {
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(conn) = conn else { continue };
            if peer_uid(&conn) != Some(crate::config::uid()) {
                continue;
            }
            let _ = conn.set_read_timeout(Some(Duration::from_secs(1)));
            let mut line = String::new();
            {
                let mut r = BufReader::new(&conn);
                if r.read_line(&mut line).is_err() {
                    continue;
                }
            }
            let mut reply = String::new();
            let mut quit = false;
            let mut cmd = line.trim_end().splitn(2, ' ');
            match (cmd.next(), cmd.next()) {
                (Some("S"), Some(session)) => {
                    let st = state.lock().unwrap();
                    if st.last_heard.elapsed() <= Duration::from_secs(st.stale_after_s) {
                        if let Some(text) = st.sessions.get(session) {
                            reply = text.clone();
                        }
                    }
                }
                (Some("P"), _) => reply = std::process::id().to_string(),
                (Some("Q"), _) => {
                    reply = std::process::id().to_string();
                    quit = true;
                }
                (Some("L"), _) => reply = crate::logging::recent().join("\n"),
                _ => {}
            }
            let mut conn = conn;
            let _ = conn.write_all(reply.as_bytes());
            let _ = conn.write_all(b"\n");
            let _ = conn.flush();
            if quit {
                // the SSE thread is blocked in its read; nothing is
                // half-written that matters, and the kernel frees the
                // socket name with the process
                std::process::exit(0);
            }
        }
    });
}

/// One request, one answer read to the daemon's close. None when the
/// daemon isn't there.
fn request(cmd: &str) -> Option<String> {
    let mut c = UnixStream::connect_addr(&addr().ok()?).ok()?;
    c.set_read_timeout(Some(Duration::from_millis(1500))).ok()?;
    c.write_all(cmd.as_bytes()).ok()?;
    c.write_all(b"\n").ok()?;
    let mut out = String::new();
    BufReader::new(c).read_to_string(&mut out).ok()?;
    Some(out.trim_end_matches('\n').to_string())
}

/// The bare command's whole read: its session's line, if the daemon has
/// one and isn't stale. None when the daemon is gone or knows nothing.
pub fn line(session: &str) -> Option<String> {
    let text = request(&format!("S {session}"))?;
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

/// Ask the daemon to exit, then wait for its name to go. True when it
/// is gone (or never was).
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

#[repr(C)]
struct UCred {
    pid: i32,
    uid: u32,
    gid: u32,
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

const SOL_SOCKET: i32 = 1;
const SO_PEERCRED: i32 = 17;

/// The uid at the other end of a connection (std's peer_cred is still
/// unstable, and this is one getsockopt).
fn peer_uid(s: &UnixStream) -> Option<u32> {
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
