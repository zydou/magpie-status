//! The daemon's feed loop: one SSE connection, every session's line in
//! one shared cache.
//!
//! The state is one map — session id → that session's current route —
//! re-rendered and rewritten on every change. The patched gateway names
//! the session on every event, so the map is filled by the feed alone.
//! Against an unpatched gateway (no session in the events) the daemon
//! falls back to the polling shape the bash script had: the
//! concurrency listing carries the session, and the snapshot's phases
//! are grafted onto it by route id. Whichever gateway it finds, the
//! cache the bare command reads is the same.

use crate::cache;
use crate::config::{self, Config};
use crate::lock;
use crate::logging;
use crate::render::{Event, Route};
use crate::sse::{self, StreamEnd};
use std::collections::HashMap;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

/// Reconnect backoff: 1 s doubling to 60 s; reset on any successful
/// event, which a healthy stream delivers at least every 15 s (the
/// heartbeat alone).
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
    /// Each session's current route, by session id.
    sessions: HashMap<String, Route>,
    /// Each route's session, by route id — an event names one of the two;
    /// the pair map serves either.
    by_route: HashMap<String, String>,
    cursor: String,
    /// True once an event has told a session id (the patched gateway).
    /// Until then the fallback polls concurrency instead.
    patched: bool,
    backoff: Duration,
}

impl Feed {
    fn new(cfg: Config) -> Feed {
        Feed {
            cfg,
            sessions: HashMap::new(),
            by_route: HashMap::new(),
            cursor: String::new(),
            patched: false,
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
            match self.cycle(state, &http) {
                // the unpatched gateway's poll is a cadence, not a
                // failure: it already rested its own 2 s, and backing off
                // would only make a busy gateway read slower
                Cycle::Polled => {
                    self.backoff = Duration::from_secs(1);
                }
                Cycle::Retry => {
                    logging::log(
                        "stream ended; backing off",
                        &[("seconds", &self.backoff.as_secs().to_string())],
                    );
                    std::thread::sleep(self.backoff);
                    self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
                }
            }
        }
    }

    /// One connect/read cycle, ending in a retry or a poll.
    fn cycle(&mut self, state: &Path, http: &sse::Http) -> Cycle {
        // a snapshot first (a fresh cursor), and, on an unpatched
        // gateway, the sessions to graft onto the route ids
        match http.snapshot(&self.cfg.base_url, &self.cfg.key) {
            Ok(snap) => {
                self.apply_snapshot(&snap);
                self.cursor = snap.cursor.clone();
            }
            Err(401) | Err(403) => {
                // a denied read-only key is an operator error: log it and
                // keep the backoff, so the operator sees it in the log
                // when they look, and a fixed key heals on its own
                logging::log("snapshot denied (key off, held or wrong)", &[]);
                return Cycle::Retry;
            }
            Err(_) => return Cycle::Retry,
        }
        // an unpatched gateway never tells a session: poll the
        // concurrency listing instead of waiting for events that can't
        // name one
        if !self.patched {
            return self.poll_unpatched(state, http);
        }
        let mut stream = match http.open_stream(&self.cfg.base_url, &self.cfg.key, &self.cursor) {
            Ok(s) => s,
            Err(409) => return Cycle::Retry, // restart of the gateway: cycle again
            Err(401) | Err(403) => {
                logging::log("stream denied (key off, held or wrong)", &[]);
                return Cycle::Retry;
            }
            Err(_) => return Cycle::Retry,
        };
        let sessions = &mut self.sessions;
        let by_route = &mut self.by_route;
        let state = state.to_path_buf();
        let end = stream.run(&mut |ev: &Event| {
            apply_event(sessions, by_route, ev);
            write_cache(&state, sessions);
            true
        });
        match end {
            StreamEnd::Ended | StreamEnd::ReadFailed => Cycle::Retry,
        }
    }

    /// The unpatched gateway's whole cycle: one poll of the concurrency
    /// listing (which names each going request's session and route id)
    /// grafted onto the snapshot's phases, then a short rest. The bash
    /// script's shape, without its idle-session cleverness — a daemon
    /// polls while it runs either way.
    fn poll_unpatched(&mut self, state: &Path, http: &sse::Http) -> Cycle {
        let text = match http.concurrency(&self.cfg.base_url, &self.cfg.key) {
            Ok(t) => t,
            Err(401) | Err(403) => {
                logging::log("concurrency denied (key off, held or wrong)", &[]);
                return Cycle::Retry;
            }
            Err(_) => return Cycle::Retry,
        };
        let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        if let Some(active) = v.get("active").and_then(|a| a.as_array()) {
            self.sessions.clear();
            for a in active {
                let session = a.get("session").and_then(|s| s.as_str()).unwrap_or("");
                if session.is_empty() {
                    continue;
                }
                let provider = a.get("provider").and_then(|s| s.as_str()).map(String::from);
                let model = a.get("model").and_then(|s| s.as_str()).map(String::from);
                // concurrency's phase is the gateway's own wait words
                // (upstream, rpm, slot, …), not the feed's route phases;
                // the nearest line the renderer can draw is the word
                // itself, prefixed as the bash script prefixed it
                let phase = a
                    .get("phase")
                    .and_then(|s| s.as_str())
                    .unwrap_or("upstream")
                    .to_string();
                let route = Route {
                    phase,
                    provider,
                    model,
                    ..Default::default()
                };
                if route.line().is_some() {
                    self.sessions.insert(session.to_string(), route);
                }
            }
            write_cache(state, &self.sessions);
        }
        std::thread::sleep(Duration::from_secs(2));
        Cycle::Polled
    }

    /// Seed the map from a snapshot: every going request, with its
    /// session when the patched gateway tells it.
    fn apply_snapshot(&mut self, snap: &sse::Snapshot) {
        let v: serde_json::Value = match serde_json::from_str(&snap.text) {
            Ok(v) => v,
            Err(_) => return,
        };
        let routes = match v.get("routes").and_then(|r| r.as_array()) {
            Some(r) => r,
            None => return,
        };
        for r in routes {
            if let Ok(route) = serde_json::from_value::<Route>(r.clone()) {
                if !route.session.is_empty() {
                    self.patched = true;
                    let session = route.session.clone();
                    self.by_route.insert(route.id.clone(), session.clone());
                    if route.line().is_some() {
                        self.sessions.insert(session, route);
                    }
                }
            }
        }
    }
}

enum Cycle {
    Retry,
    /// The unpatched gateway's poll round: a cadence, not a failure.
    Polled,
}

/// The patched path: every event names the session.
fn apply_event(
    sessions: &mut HashMap<String, Route>,
    by_route: &mut HashMap<String, String>,
    ev: &Event,
) {
    let r = &ev.route;
    let session = if r.session.is_empty() {
        match by_route.get(&r.id) {
            Some(s) => s.clone(),
            None => return,
        }
    } else {
        r.session.clone()
    };
    by_route.insert(r.id.clone(), session.clone());
    match r.line() {
        Some(_) => sessions.insert(session, r.clone()),
        None => sessions.remove(&session),
    };
}

fn write_cache(state: &Path, sessions: &HashMap<String, Route>) {
    let rows: Vec<(String, String)> = sessions
        .iter()
        .filter_map(|(session, route)| route.line().map(|text| (session.clone(), text)))
        .collect();
    if let Err(e) = cache::write(state, &rows) {
        logging::log("cache write failed", &[("error", &e.to_string())]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(phase: &str, session: &str) -> Event {
        Event {
            kind: "route_changed".into(),
            route: Route {
                id: "9ix".into(),
                session: session.into(),
                phase: phase.into(),
                ..Default::default()
            },
        }
    }

    #[test]
    fn patched_events_track_the_session() {
        let mut sessions = HashMap::new();
        let mut by_route = HashMap::new();
        apply_event(&mut sessions, &mut by_route, &ev("attempt", "s1"));
        apply_event(&mut sessions, &mut by_route, &ev("responding", "s1"));
        assert_eq!(sessions["s1"].phase, "responding");
        apply_event(&mut sessions, &mut by_route, &ev("done", "s1"));
        assert!(sessions.is_empty());
    }
}
