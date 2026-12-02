//! The text of one session's line, from the feed's events.
//!
//! The daemon keeps each session's route state and re-renders its line on
//! every change; what the line shows is the same shape the bash script
//! drew, with the patch's addition the bash script could never have:
//! the reply's running token count while it streams.
//!
//! ```text
//! route                      no try out at a vendor yet
//! holding: sensenova/glm-5.3  at a vendor, nothing back yet
//! streaming: sensenova/glm-5.3 · 2.3k tok   content is coming
//! retry: trae-cn/deepseek      last try failed, the next is out
//! ```

use serde::Deserialize;

/// One route as the feed tells it. The fields beyond the upstream six
/// (session, kind, bytes, contentAt, estTok) come from this deployment's
/// patched gateway; an unpatched one simply never sends them, and the
/// line degrades to the phase words alone.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Route {
    pub id: String,
    pub session: String,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub attempt: i64,
    pub phase: String,
    pub ttft_ms: Option<i64>,
    pub bytes: Option<i64>,
    #[serde(rename = "contentAt")]
    pub content_at: Option<i64>,
    #[serde(rename = "estTok")]
    pub est_tok: Option<i64>,
}

/// The SSE event the feed sends: `kind` + `route` + (for a stream that
/// fell behind) `active`. A `route_progress` event carries the same
/// shape with kind set and phase untouched.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Event {
    pub kind: String,
    pub route: Route,
}

impl Route {
    /// The line's text. `None` when the route is done or dropped: the
    /// session leaves the active set entirely.
    pub fn line(&self) -> Option<String> {
        let who = match (&self.provider, &self.model) {
            (Some(p), Some(m)) if !p.is_empty() && !m.is_empty() => format!("{p}/{m}"),
            _ => String::new(),
        };
        let text = match self.phase.as_str() {
            "started" => "route".to_string(),
            "attempt" => with_who("holding", &who),
            "responding" => {
                let base = with_who("streaming", &who);
                let extra = match self.est_tok {
                    Some(t) if t > 0 => Some(fmt_tokens(t)),
                    _ => match self.bytes {
                        Some(b) if b > 0 => Some(fmt_bytes(b)),
                        _ => None,
                    },
                };
                match extra {
                    Some(e) => format!("{base} · {e}"),
                    None => base,
                }
            }
            "attempt_done" => with_who("retry", &who),
            "done" | "dropped" => return None,
            _ => with_who("holding", &who),
        };
        Some(text)
    }
}

fn with_who(word: &str, who: &str) -> String {
    if who.is_empty() {
        word.to_string()
    } else {
        format!("{word}: {who}")
    }
}

/// 1234 → "1.2k", 43008 → "43k", 1400 → "1.4k" (one decimal, dropped
/// when 0) — the footer style htb's usage line set.
pub fn fmt_tokens(t: i64) -> String {
    if t < 1000 {
        t.to_string()
    } else if t < 1_000_000 {
        let k = t as f64 / 1000.0;
        if (k - k.floor()) < 0.05 {
            format!("{}k", k.floor() as i64)
        } else {
            format!("{k:.1}k")
        }
    } else {
        let m = t as f64 / 1_000_000.0;
        if (m - m.floor()) < 0.05 {
            format!("{}m", m.floor() as i64)
        } else {
            format!("{m:.1}m")
        }
    }
}

fn fmt_bytes(b: i64) -> String {
    if b < 1024 {
        format!("{b}B")
    } else {
        fmt_tokens(b) + "B"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(phase: &str) -> Route {
        Route {
            phase: phase.into(),
            ..Default::default()
        }
    }

    #[test]
    fn phases_render() {
        assert_eq!(route("started").line().unwrap(), "route");
        assert_eq!(route("attempt").line().unwrap(), "holding");
        assert_eq!(route("attempt_done").line().unwrap(), "retry");
        assert!(route("done").line().is_none());
        assert!(route("dropped").line().is_none());
    }

    #[test]
    fn who_is_named() {
        let mut r = route("attempt");
        r.provider = Some("sensenova".into());
        r.model = Some("glm-5.3".into());
        assert_eq!(r.line().unwrap(), "holding: sensenova/glm-5.3");
    }

    #[test]
    fn streaming_shows_progress() {
        let mut r = route("responding");
        r.provider = Some("p".into());
        r.model = Some("m".into());
        r.est_tok = Some(1234);
        assert_eq!(r.line().unwrap(), "streaming: p/m · 1.2k");
        // no rate learned yet (estTok 0): the bytes stand in
        r.est_tok = Some(0);
        r.bytes = Some(4096);
        assert_eq!(r.line().unwrap(), "streaming: p/m · 4.1kB");
        // nothing counted at all: the word alone
        r.bytes = Some(0);
        assert_eq!(r.line().unwrap(), "streaming: p/m");
    }

    #[test]
    fn token_counts() {
        assert_eq!(fmt_tokens(999), "999");
        assert_eq!(fmt_tokens(1400), "1.4k");
        assert_eq!(fmt_tokens(43008), "43k");
        assert_eq!(fmt_tokens(2_300_000), "2.3m");
    }

    #[test]
    fn json_shapes_parse() {
        // upstream's shape (no session, no progress fields)
        let ev: Event = serde_json::from_str(
            r#"{"kind":"first_content","active":1,"route":{"id":"9ix","agent":"claude","provider":"p","model":"m","attempt":1,"phase":"responding","ttft_ms":1946}}"#,
        )
        .unwrap();
        assert_eq!(ev.kind, "first_content");
        assert_eq!(ev.route.phase, "responding");
        assert_eq!(ev.route.line().unwrap(), "streaming: p/m");
        // the patched shape
        let ev: Event = serde_json::from_str(
            r#"{"kind":"route_progress","route":{"id":"9ix","session":"s","phase":"responding","estTok":2300}}"#,
        )
        .unwrap();
        assert_eq!(ev.route.session, "s");
        // no provider on a progress event: the word and the count, no
        // dangling separator
        assert_eq!(ev.route.line().unwrap(), "streaming · 2.3k");
    }
}
