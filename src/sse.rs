//! The SSE client: one streaming GET, read line by line, forever.
//!
//! ureq is a synchronous client with no streaming-SSE sugar, which is
//! precisely what fits: a daemon is a loop around "open, read until EOF,
//! back off, reopen". Reconnects are part of the protocol, not an error
//! path — the gateway ends the stream on its own drain, on a rotated
//! key, on 512 events of backlog, and the epoch changes whenever it
//! restarts (a 409 means: take a snapshot, then come back).

use crate::render::Route;
use std::io::{BufRead, BufReader};
use std::time::Duration;

/// Two agents, two rules. The short one carries a 10 s global budget and
/// makes the request that must answer (the snapshot); the stream agent
/// bounds its connect and the wait for the response headers, but not the
/// body read — that is the point of it, waiting for the gateway's next
/// event or its 15 s heartbeat, and a body budget would end a healthy
/// connection. Statuses come back as responses on both (never as
/// errors), so a 409 is told apart from a dead network.
pub struct Http {
    quick: ureq::Agent,
    stream: ureq::Agent,
}

impl Http {
    pub fn new() -> Http {
        Http {
            quick: quick_agent(),
            stream: stream_agent(),
        }
    }
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}

fn quick_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into()
}

fn stream_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(10)))
        .build()
        .into()
}

pub struct Sse {
    reader: BufReader<ureq::BodyReader<'static>>,
}

/// One GET read whole, within `within` from connect to the last byte:
/// the body as text, None on any failure or a non-200. It builds its own
/// agent for the deadline, since both of the daemon's carry a longer one.
pub fn get(url: &str, key: &str, within: Duration) -> Option<String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(within))
        .build()
        .into();
    let resp = agent
        .get(url)
        .header("Authorization", &format!("Bearer {key}"))
        .call()
        .ok()?;
    (resp.status().as_u16() == 200)
        .then(|| resp.into_body().read_to_string().ok())
        .flatten()
}

impl Http {
    /// Open the stream after `cursor`. Err carries the HTTP status (0 for
    /// a transport failure). The open goes out on the stream agent, whose
    /// connect and header budgets bound the wait.
    pub fn open_stream(&self, base: &str, key: &str, cursor: &str) -> Result<Sse, u16> {
        let resp = match self
            .stream
            .get(&format!("{base}/v1/magpie/route-events"))
            .header("Authorization", &format!("Bearer {key}"))
            .query("after", cursor)
            .call()
        {
            Ok(r) => r,
            Err(_) => return Err(0),
        };
        let status = resp.status().as_u16();
        if status != 200 {
            return Err(status);
        }
        let reader = resp.into_body().into_reader();
        Ok(Sse {
            reader: BufReader::new(reader),
        })
    }
}

impl Sse {
    /// Read events until the stream ends, handing each route to
    /// `on_route`. Every event on this feed is one route's state —
    /// `request_finished`, `attempt_started`, `first_content`,
    /// `route_progress` — so the event wrapper is not kept: the route is
    /// all the daemon reads.
    pub fn run(&mut self, mut on_route: impl FnMut(&Route)) {
        let mut line = String::new();
        let mut data = String::new();
        loop {
            line.clear();
            match self.reader.read_line(&mut line) {
                Ok(0) => return,
                Ok(_) => {}
                Err(_) => return,
            }
            let l = line.trim_end_matches(['\r', '\n']);
            if let Some(d) = l.strip_prefix("data: ") {
                // events are single-line JSON on this feed
                data = d.to_string();
            } else if l.is_empty() {
                if !data.is_empty()
                    && let Ok(ev) = serde_json::from_str::<WireEvent>(&data)
                {
                    on_route(&ev.route);
                }
                data.clear();
            }
        }
    }
}

/// One event as the wire carries it: the route, and the wrapper's fields
/// the daemon doesn't need (cursor, kind, active) left unread.
#[derive(serde::Deserialize)]
pub(crate) struct WireEvent {
    route: Route,
}

/// One snapshot: the cursor to connect after, and every request going
/// now. The patched gateway tells each route's session, so the snapshot
/// alone seeds every session's line.
#[derive(serde::Deserialize)]
pub struct Snapshot {
    pub cursor: String,
    pub routes: Vec<Route>,
}

impl Http {
    pub fn snapshot(&self, base: &str, key: &str) -> Result<Snapshot, u16> {
        let resp = self
            .quick
            .get(&format!("{base}/v1/magpie/route-events/snapshot"))
            .header("Authorization", &format!("Bearer {key}"))
            .call();
        match resp {
            Ok(r) => {
                let status = r.status().as_u16();
                if status != 200 {
                    return Err(status);
                }
                match r.into_body().read_to_string() {
                    Ok(text) => serde_json::from_str(&text).map_err(|_| 0),
                    Err(_) => Err(0),
                }
            }
            Err(_) => Err(0),
        }
    }
}
