//! The daemon's feed loop: one SSE connection, every session's line and
//! each of its subagents' kept in memory.
//!
//! The state is one map — session id → (subagent id → line) — seeded from
//! a snapshot on every (re)connect and moved by each event after it; the
//! conversation's own line is the entry under "". A line stays after its
//! request ends: `done` and `dropped` are lines of their own, and nothing
//! is removed until that session's or subagent's next request replaces
//! it. Only a route that showed a reply or failed may replace a line: a
//! quiet non-streamed success (Claude Code's title helper and the like)
//! leaves the line — and its last real reply's totals — alone. The
//! gateway this targets carries the route-events patch (cli-tools/magpie):
//! every event names the session and the subagent it is of, and a
//! streaming reply's running totals come as `route_progress` events.
//! There is no unpatched fallback: an unpatched gateway yields no
//! session, so the map stays empty (and the status item blank), which is
//! the honest answer when the two versions don't match.

use crate::config::{self, Config};
use crate::ipc::{self, Session, State};
use crate::logging;
use crate::render::Route;
use crate::sse;
use std::collections::{HashMap, HashSet};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Reconnect backoff: 1 s doubling to 60 s, reset by a cycle that heard
/// anything (a healthy stream delivers at least the 15 s heartbeat).
const BACKOFF_MAX: Duration = Duration::from_secs(60);

pub fn run_daemon() -> ExitCode {
    let listener = match ipc::serve() {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            logging::log("another daemon already holds the socket", &[]);
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("cannot bind the daemon socket: {e}");
            return ExitCode::FAILURE;
        }
    };
    let cfg = match Config::load(&config::config_dir()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let state = Arc::new(Mutex::new(State {
        sessions: HashMap::new(),
        cfg: Arc::new(cfg.clone()),
        status: None,
        read: HashSet::new(),
        reading: false,
    }));
    ipc::spawn_server(listener, Arc::clone(&state));
    logging::log(
        "daemon started",
        &[("pid", &std::process::id().to_string())],
    );
    Feed::new(cfg, state).run();
    ExitCode::SUCCESS
}

struct Feed {
    cfg: Config,
    state: Arc<Mutex<State>>,
    cursor: String,
    backoff: Duration,
}

impl Feed {
    fn new(cfg: Config, state: Arc<Mutex<State>>) -> Feed {
        Feed {
            cfg,
            state,
            cursor: String::new(),
            backoff: Duration::from_secs(1),
        }
    }

    fn run(&mut self) {
        let http = sse::Http::new();
        loop {
            // fresh config each cycle: a rotated key never needs a restart,
            // and a new style dresses the stored lines from the next read on
            if let Ok(c) = Config::load(&config::config_dir()) {
                self.cfg = c;
                self.state.lock().unwrap().cfg = Arc::new(self.cfg.clone());
            }
            if self.cycle(&http) {
                self.backoff = Duration::from_secs(1);
            }
            logging::log(
                "stream ended; backing off",
                &[("seconds", &self.backoff.as_secs().to_string())],
            );
            std::thread::sleep(self.backoff);
            self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
        }
    }

    /// One connect/read cycle: the snapshot seeds the map (every request
    /// going now, its session told on every route) and the cursor; the
    /// stream then moves the map event by event. True when anything was
    /// heard, so a reconnect after a long healthy run is quick.
    fn cycle(&mut self, http: &sse::Http) -> bool {
        let snap = match http.snapshot(&self.cfg.base_url, &self.cfg.key) {
            Ok(s) => s,
            Err(status) => {
                if status == 401 || status == 403 {
                    // an operator error to surface in the log; a fixed
                    // key heals on the next cycle, one is re-read anyway
                    logging::log("snapshot denied (key off, held or wrong)", &[]);
                }
                return false;
            }
        };
        self.cursor = snap.cursor;
        {
            let mut st = self.state.lock().unwrap();
            // no clear: a session whose request ended while the stream
            // was down keeps its last line, and the snapshot only adds
            // the requests still going now
            for r in &snap.routes {
                track(&mut st.sessions, r);
            }
        }
        let mut stream = match http.open_stream(&self.cfg.base_url, &self.cfg.key, &self.cursor) {
            Ok(s) => s,
            Err(status) => {
                if status == 401 || status == 403 {
                    logging::log("stream denied (key off, held or wrong)", &[]);
                }
                return false;
            }
        };
        let state = &self.state;
        let mut heard = false;
        stream.run(&mut |r: &Route| {
            heard = true;
            track(&mut state.lock().unwrap().sessions, r);
        });
        heard
    }
}

/// Move the line of the session and subagent the route is of. Only a
/// route that has shown a reply or failed may write it, and once it has,
/// every phase of it follows to `done` / `dropped` (a retry's attempt
/// line included). A quiet route — started, attempt, a non-streamed
/// success — leaves the line alone: it is a helper call whose line would
/// only push the last real reply's totals off the status item. A route
/// without a session or an id is not tracked.
fn track(sessions: &mut HashMap<String, HashMap<String, Session>>, r: &Route) {
    if r.session.is_empty() || r.id.is_empty() {
        return;
    }
    let s = sessions
        .entry(r.session.clone())
        .or_default()
        .entry(r.sub.clone())
        .or_default();
    if s.shown.contains(&r.id) || r.worth_showing() {
        s.route = Some(r.clone());
        s.shown.insert(r.id.clone());
    }
    if r.phase == "done" || r.phase == "dropped" {
        s.last_done = Some(r.clone());
        s.shown.remove(&r.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{ICON_BYTES, ICON_TOTAL, ICON_TPS, ICON_TTFT, Style};

    fn route(phase: &str, session: &str) -> Route {
        Route {
            id: "r1".into(),
            session: session.into(),
            phase: phase.into(),
            ..Default::default()
        }
    }

    /// The session's own line as a read would render it, the shipped style.
    fn line(sessions: &HashMap<String, HashMap<String, Session>>, session: &str) -> String {
        sessions[session][""]
            .route
            .as_ref()
            .expect("a line")
            .line(0, &Style::default(), None)
    }

    #[test]
    fn a_streamed_request_follows_every_phase_to_done() {
        let mut sessions = HashMap::new();
        // connecting: a quiet route does not touch the line
        track(&mut sessions, &route("started", "s1"));
        track(&mut sessions, &route("attempt", "s1"));
        assert!(sessions["s1"][""].route.is_none());
        // the first content puts it on the line
        let mut r = route("responding", "s1");
        r.ttft_ms = 1200;
        r.bytes = 400;
        track(&mut sessions, &r);
        assert_eq!(
            line(&sessions, "s1"),
            format!("responding {ICON_BYTES} 400 B {ICON_TTFT} 1.2s")
        );
        // and the line stays through done
        r.phase = "done".into();
        r.ms = 4000;
        r.bytes = 5000;
        r.est_tok = 300;
        track(&mut sessions, &r);
        assert_eq!(
            line(&sessions, "s1"),
            format!(
                "done {ICON_BYTES} 4.9 KB ≈ 300 tok {ICON_TTFT} 1.2s {ICON_TPS} 107 tok/s {ICON_TOTAL} 4.0s"
            )
        );
    }

    #[test]
    fn a_quiet_helper_never_touches_the_line() {
        let mut sessions = HashMap::new();
        // the last real reply leaves its done line
        let mut done = route("done", "s1");
        done.id = "main".into();
        done.bytes = 49_459;
        done.ttft_ms = 800;
        done.ms = 6755;
        track(&mut sessions, &done);
        let kept = line(&sessions, "s1");
        assert_eq!(
            kept,
            format!("done {ICON_BYTES} 48.3 KB {ICON_TTFT} 0.8s {ICON_TOTAL} 6.8s")
        );

        // a non-streamed helper call: started → attempt → progress with
        // bytes but no ttft → attempt_done → done, a quiet success all
        // the way; none of it may move the line
        let helper = [
            ("started", 0, 0),
            ("attempt", 0, 0),
            ("attempt", 0, 1252),
            ("attempt_done", 2464, 1252),
            ("done", 2490, 1252),
        ];
        for (phase, ms, bytes) in helper {
            let mut h = route(phase, "s1");
            h.id = "helper".into();
            h.provider = "anthropic".into();
            h.model = "claude-opus-5-5".into();
            h.ms = ms;
            h.bytes = bytes;
            track(&mut sessions, &h);
            assert_eq!(line(&sessions, "s1"), kept, "phase {phase} moved the line");
        }
    }

    #[test]
    fn a_failure_shows_and_its_retry_follows() {
        let mut sessions = HashMap::new();
        let mut r = route("attempt_done", "s1");
        r.failed = true;
        r.error = "quota used up".into();
        track(&mut sessions, &r);
        assert_eq!(
            line(&sessions, "s1"),
            format!("attempt_done {ICON_BYTES} 0 B · error: quota used up")
        );
        // the route is on the line now, so its retry's connecting line shows
        let mut a = route("attempt", "s1");
        a.attempt = 2;
        a.provider = "anthropic".into();
        a.model = "claude-opus-5-5".into();
        track(&mut sessions, &a);
        assert_eq!(
            line(&sessions, "s1"),
            format!("attempt: anthropic/claude-opus-5-5 {ICON_BYTES} 0 B · attempt 2")
        );
    }

    #[test]
    fn a_canceled_helper_leaves_the_line_alone() {
        let mut sessions = HashMap::new();
        let mut done = route("done", "s1");
        done.id = "main".into();
        done.bytes = 49_459;
        done.ttft_ms = 800;
        track(&mut sessions, &done);
        let kept = line(&sessions, "s1");
        // a helper canceled before any content: bare error text, and the
        // gateway's `failed` leaves cancellations out — it is still quiet
        let mut c = route("done", "s1");
        c.id = "helper".into();
        c.error = "the agent canceled the request".into();
        c.ms = 900;
        track(&mut sessions, &c);
        assert_eq!(line(&sessions, "s1"), kept);
    }

    #[test]
    fn a_shown_reply_keeps_showing_its_cancel() {
        let mut sessions = HashMap::new();
        let mut r = route("responding", "s1");
        r.ttft_ms = 1000;
        track(&mut sessions, &r);
        let mut c = route("done", "s1");
        c.ttft_ms = 1000;
        c.ms = 4000;
        c.error = "the agent canceled the request".into();
        track(&mut sessions, &c);
        assert_eq!(
            line(&sessions, "s1"),
            format!(
                "done {ICON_BYTES} 0 B {ICON_TTFT} 1.0s {ICON_TOTAL} 4.0s · error: the agent canceled the request"
            )
        );
    }

    #[test]
    fn a_quiet_route_that_streams_is_shown_from_the_first_content() {
        let mut sessions = HashMap::new();
        track(&mut sessions, &route("started", "s1"));
        let mut r = route("responding", "s1");
        r.ttft_ms = 2685;
        r.bytes = 473;
        track(&mut sessions, &r);
        assert_eq!(
            line(&sessions, "s1"),
            format!("responding {ICON_BYTES} 473 B {ICON_TTFT} 2.7s")
        );
    }

    #[test]
    fn a_route_without_a_session_or_id_is_ignored() {
        let mut sessions = HashMap::new();
        track(&mut sessions, &route("attempt", ""));
        let mut no_id = route("attempt", "s1");
        no_id.id.clear();
        track(&mut sessions, &no_id);
        assert!(sessions.is_empty());
    }

    #[test]
    fn a_subagents_route_moves_its_own_line_only() {
        let mut sessions = HashMap::new();
        // the session's own reply leaves its line
        let mut main = route("done", "s1");
        main.id = "main".into();
        main.bytes = 1000;
        main.ttft_ms = 500;
        track(&mut sessions, &main);
        // a subagent of the same session answers concurrently
        let mut sub = route("responding", "s1");
        sub.id = "sub1".into();
        sub.sub = "a1".into();
        sub.bytes = 400;
        sub.ttft_ms = 300;
        track(&mut sessions, &sub);
        // the session's line is its own still; the subagent's is separate
        assert_eq!(
            line(&sessions, "s1"),
            format!("done {ICON_BYTES} 1000 B {ICON_TTFT} 0.5s")
        );
        let sub_line = sessions["s1"]["a1"].route.as_ref().unwrap();
        assert_eq!(
            sub_line.line(0, &Style::subagent(), None),
            format!("responding {ICON_BYTES} 400 B")
        );
        // another subagent has had nothing yet
        assert!(!sessions["s1"].contains_key("a2"));
    }
}
