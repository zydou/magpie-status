//! The text of one session's line, from the feed's routes.
//!
//! The daemon keeps each session's route and re-renders its line on every
//! change; what the line shows is the same shape the bash script drew,
//! with the patch's addition the bash script could never have: the
//! reply's running token count while it streams.
//!
//! ```text
//! route                      no try out at a vendor yet
//! holding: sensenova/glm-5.3  at a vendor, nothing back yet
//! streaming: sensenova/glm-5.3 · 2.3k   content is coming
//! retry: trae-cn/deepseek      last try failed, the next is out
//! ```

use serde::Deserialize;

/// One route as the patched gateway tells it, cut to what the line shows:
/// which session, which vendor/model, the phase, and — while content
/// streams — the running totals.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Route {
    pub session: String,
    pub provider: String,
    pub model: String,
    pub phase: String,
    pub bytes: i64,
    #[serde(rename = "estTok")]
    pub est_tok: i64,
}

impl Route {
    /// The line's text. `None` when the route is done or dropped: the
    /// session leaves the active set entirely.
    pub fn line(&self) -> Option<String> {
        let who = if self.provider.is_empty() || self.model.is_empty() {
            String::new()
        } else {
            format!("{}/{}", self.provider, self.model)
        };
        let text = match self.phase.as_str() {
            "started" => "route".to_string(),
            "attempt" => with_who("holding", &who),
            "responding" => {
                let base = with_who("streaming", &who);
                let extra = if self.est_tok > 0 {
                    Some(fmt_tokens(self.est_tok))
                } else if self.bytes > 0 {
                    Some(fmt_bytes(self.bytes))
                } else {
                    None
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
fn fmt_tokens(t: i64) -> String {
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
        r.provider = "sensenova".into();
        r.model = "glm-5.3".into();
        assert_eq!(r.line().unwrap(), "holding: sensenova/glm-5.3");
    }

    #[test]
    fn streaming_shows_progress() {
        let mut r = route("responding");
        r.provider = "p".into();
        r.model = "m".into();
        r.est_tok = 1234;
        assert_eq!(r.line().unwrap(), "streaming: p/m · 1.2k");
        // no rate learned yet (estTok 0): the bytes stand in
        r.est_tok = 0;
        r.bytes = 4096;
        assert_eq!(r.line().unwrap(), "streaming: p/m · 4.1kB");
        // nothing counted at all: the word alone
        r.bytes = 0;
        assert_eq!(r.line().unwrap(), "streaming: p/m");
    }

    #[test]
    fn token_counts() {
        assert_eq!(fmt_tokens(999), "999");
        assert_eq!(fmt_tokens(1400), "1.4k");
        assert_eq!(fmt_tokens(43008), "43k");
        assert_eq!(fmt_tokens(2_300_000), "2.3m");
    }
}
