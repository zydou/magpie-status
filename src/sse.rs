//! The SSE client: one streaming GET, read line by line, forever.
//!
//! ureq is a synchronous client with no streaming-SSE sugar, which is
//! precisely what fits: a daemon is a loop around "open, read until EOF,
//! back off, reopen". Reconnects are part of the protocol, not an error
//! path — the gateway ends the stream on its own drain, on a rotated
//! key, on 512 events of backlog, and the epoch changes whenever it
//! restarts (a 409 means: take a snapshot, then come back).

use crate::render::Event;
use std::io::{BufRead, BufReader};
use std::time::Duration;

/// What one connection's read loop ends with. The server-side verdicts
/// (409 snapshot required, 401/403 denied) arrive at the open, as
/// Err(status); the read itself only ever ends two ways.
pub enum StreamEnd {
    /// The stream ended: the gateway's drain, a rotated key, backlog —
    /// back off briefly and come back.
    Ended,
    /// The read broke mid-flight (a dropped connection).
    ReadFailed,
}

/// Two agents, two rules. The short one carries a 10 s global budget and
/// makes every request that must answer (the snapshot, the stream's
/// open); the stream agent has no timeout at all, for the read side of
/// an open stream is the point of it — it waits for the gateway's next
/// event or its 15 s heartbeat, and a timeout there would end a healthy
/// connection. Statuses come back as responses on both (never as
/// errors), so a 409 is told apart from a dead network.
pub struct Http {
    quick: ureq::Agent,
    stream: ureq::Agent,
}

impl Http {
    pub fn new() -> Http {
        Http {
            quick: agent_with_timeout(),
            stream: agent_without_timeout(),
        }
    }
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}

fn agent_with_timeout() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into()
}

fn agent_without_timeout() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into()
}

pub struct Sse {
    reader: BufReader<ureq::BodyReader<'static>>,
}

impl Http {
    /// Open the stream after `cursor`. Err carries the HTTP status (0 for
    /// a transport failure). The open goes out on the quick agent (it
    /// must answer), the body is read with none.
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
    /// Read events until the stream ends. `on_event` is told each; the
    /// read stops early when it returns false (the daemon is stopping).
    pub fn run(&mut self, mut on_event: impl FnMut(&Event) -> bool) -> StreamEnd {
        let mut line = String::new();
        let mut data = String::new();
        loop {
            line.clear();
            match self.reader.read_line(&mut line) {
                Ok(0) => return StreamEnd::Ended,
                Ok(_) => {}
                Err(_) => return StreamEnd::ReadFailed,
            }
            let l = line.trim_end_matches(['\r', '\n']);
            if let Some(d) = l.strip_prefix("data: ") {
                // events are single-line JSON on this feed
                data = d.to_string();
            } else if l.is_empty() {
                if !data.is_empty() {
                    if let Ok(ev) = serde_json::from_str::<Event>(&data) {
                        if !on_event(&ev) {
                            return StreamEnd::Ended;
                        }
                    }
                }
                data.clear();
            }
        }
    }
}

/// One snapshot: the cursor to connect after, and every request going
/// now. The patched gateway tells each route's session in it; an
/// unpatched one doesn't, and the snapshot alone can't map a route to a
/// session (see feed.rs for the fallback path).
pub struct Snapshot {
    pub cursor: String,
    pub text: String,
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
                    Ok(text) => Ok(Snapshot {
                        cursor: serde_json::from_str::<serde_json::Value>(&text)
                            .ok()
                            .and_then(|v| v.get("cursor")?.as_str().map(|s| s.to_string()))
                            .unwrap_or_default(),
                        text,
                    }),
                    Err(_) => Err(0),
                }
            }
            Err(_) => Err(0),
        }
    }

    /// The unpatched gateway's listing (feed.rs's fallback path).
    pub fn concurrency(&self, base: &str, key: &str) -> Result<String, u16> {
        let resp = self
            .quick
            .get(&format!("{base}/v1/magpie/concurrency"))
            .header("Authorization", &format!("Bearer {key}"))
            .call();
        match resp {
            Ok(r) => {
                let status = r.status().as_u16();
                if status != 200 {
                    return Err(status);
                }
                r.into_body().read_to_string().map_err(|_| 0)
            }
            Err(_) => Err(0),
        }
    }
}
