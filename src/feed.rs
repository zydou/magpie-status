//! The daemon's feed loop: one SSE connection, every session's line kept
//! in memory.
//!
//! The state is one map — session id → its line's text — rebuilt from a
//! snapshot on every (re)connect and moved by each event after it. The
//! gateway this targets carries the route-events patch (cli-tools/magpie):
//! every event names the session, and a streaming reply's running totals
//! come as `route_progress` events. There is no unpatched fallback: an
//! unpatched gateway yields no session, so the map stays empty (and the
//! status item blank), which is the honest answer when the two versions
//! don't match.

use crate::config::{self, Config};
use crate::ipc::{self, State};
use crate::logging;
use crate::render::Route;
use crate::sse;
use std::collections::HashMap;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
        last_heard: Instant::now(),
        stale_after_s: cfg.stale_after_s,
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
            // fresh config each cycle: a rotated key never needs a restart
            if let Ok(c) = Config::load(&config::config_dir()) {
                self.state.lock().unwrap().stale_after_s = c.stale_after_s;
                self.cfg = c;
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
            st.sessions.clear();
            for r in &snap.routes {
                track(&mut st.sessions, r);
            }
            st.last_heard = Instant::now();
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
            let mut st = state.lock().unwrap();
            track(&mut st.sessions, r);
            st.last_heard = Instant::now();
        });
        heard
    }
}

/// Move one session's line: a going route sets it, a done or dropped one
/// (line() None) removes it. A route without a session is not tracked.
fn track(sessions: &mut HashMap<String, String>, r: &Route) {
    if r.session.is_empty() {
        return;
    }
    match r.line() {
        Some(text) => {
            sessions.insert(r.session.clone(), text);
        }
        None => {
            sessions.remove(&r.session);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(phase: &str, session: &str) -> Route {
        Route {
            session: session.into(),
            phase: phase.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_session_follows_its_route() {
        let mut sessions = HashMap::new();
        track(&mut sessions, &route("attempt", "s1"));
        track(&mut sessions, &route("responding", "s1"));
        assert_eq!(sessions["s1"], "streaming");
        track(&mut sessions, &route("done", "s1"));
        assert!(sessions.is_empty());
    }

    #[test]
    fn a_route_without_a_session_is_ignored() {
        let mut sessions = HashMap::new();
        track(&mut sessions, &route("attempt", ""));
        assert!(sessions.is_empty());
    }
}
