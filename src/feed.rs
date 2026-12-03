//! The daemon's feed loop: one SSE connection, every session's line in
//! one shared cache.
//!
//! The state is one map — session id → its line's text — rebuilt from a
//! snapshot on every (re)connect and moved by each event after it. The
//! gateway this targets carries the route-events patch (cli-tools/magpie):
//! every event names the session, and a streaming reply's running totals
//! come as `route_progress` events. There is no unpatched fallback: an
//! unpatched gateway yields an empty cache (and with it a hidden status
//! item), which is the honest answer when the two versions don't match.

use crate::cache;
use crate::config::{self, Config};
use crate::lock;
use crate::logging;
use crate::render::Route;
use crate::sse;
use std::collections::HashMap;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

/// Reconnect backoff: 1 s doubling to 60 s, reset by a cycle that heard
/// anything (a healthy stream delivers at least the 15 s heartbeat).
const BACKOFF_MAX: Duration = Duration::from_secs(60);

pub fn run_daemon(state: &Path) -> ExitCode {
    if let Err(e) = std::fs::create_dir_all(state) {
        eprintln!("cannot create state dir {}: {e}", state.display());
        return ExitCode::FAILURE;
    }
    let _guard = match lock::acquire(state) {
        lock::Acquire::Held(f) => f,
        lock::Acquire::Busy => {
            logging::log("another daemon already holds the lock", &[]);
            return ExitCode::FAILURE;
        }
        lock::Acquire::CantOpen(e) => {
            eprintln!("cannot open the daemon lock in {}: {e}", state.display());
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
    cache::write_stale_after_s(state, cfg.stale_after_s);
    logging::log(
        "daemon started",
        &[("pid", &std::process::id().to_string())],
    );
    let mut feed = Feed::new(cfg);
    feed.run(state);
    ExitCode::SUCCESS
}

struct Feed {
    cfg: Config,
    /// session id → its line's text, as last rendered.
    sessions: HashMap<String, String>,
    cursor: String,
    backoff: Duration,
}

impl Feed {
    fn new(cfg: Config) -> Feed {
        Feed {
            cfg,
            sessions: HashMap::new(),
            cursor: String::new(),
            backoff: Duration::from_secs(1),
        }
    }

    fn run(&mut self, state: &Path) {
        let http = sse::Http::new();
        loop {
            // fresh config each cycle: a rotated key never needs a restart
            if let Ok(c) = Config::load(&config::config_dir()) {
                self.cfg = c;
            }
            if self.cycle(state, &http) {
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
    fn cycle(&mut self, state: &Path, http: &sse::Http) -> bool {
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
        self.sessions.clear();
        for r in &snap.routes {
            track(&mut self.sessions, r);
        }
        write_cache(state, &self.sessions);
        let mut stream = match http.open_stream(&self.cfg.base_url, &self.cfg.key, &self.cursor) {
            Ok(s) => s,
            Err(status) => {
                if status == 401 || status == 403 {
                    logging::log("stream denied (key off, held or wrong)", &[]);
                }
                return false;
            }
        };
        let sessions = &mut self.sessions;
        let mut heard = false;
        stream.run(&mut |r: &Route| {
            heard = true;
            track(sessions, r);
            write_cache(state, sessions);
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

fn write_cache(state: &Path, sessions: &HashMap<String, String>) {
    let rows: Vec<(&str, &str)> = sessions
        .iter()
        .map(|(s, t)| (s.as_str(), t.as_str()))
        .collect();
    if let Err(e) = cache::write(state, &rows) {
        logging::log("cache write failed", &[("error", &e.to_string())]);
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
