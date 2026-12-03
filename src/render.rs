//! The text of one session's line, from the feed's routes.
//!
//! The line leads with the gateway's own phase, untranslated, then what
//! the patch tells: the byte count always, the estimated tokens once the
//! gateway has learned a rate, the attempt and fallback only once a retry
//! has happened, the time to first content, and the last try's error.
//! A finished request keeps its line: it stays until the session's next
//! request replaces it.
//!
//! ```text
//! started · 0 B
//! attempt: sensenova/glm-5.3 · 0 B
//! responding: sensenova/glm-5.3 · 12.1 KB ≈ 234 tok · ttft 1.9s
//! attempt_done: trae-cn/deepseek · 21.5 KB ≈ 480 tok · attempt 2 · fallback · ttft 0.8s · error: quota used up
//! done: sensenova/glm-5.3 · 12.1 KB ≈ 234 tok · ttft 1.9s
//! ```

use serde::Deserialize;

/// One route as the patched gateway tells it: which session, the phase,
/// the last try's vendor/model, its error, and the running totals.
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
    pub attempt: i64,
    pub fallback: bool,
    #[serde(rename = "ttft_ms")]
    pub ttft_ms: i64,
    pub error: String,
}

impl Route {
    /// The line's text: `<phase>[: <provider/model>] · N B[ ≈ T tok]
    /// [· attempt N · fallback][· ttft Xs][· error: <text>]`.
    /// `error_max_chars` truncates the error text, 0 for none.
    pub fn line(&self, error_max_chars: usize) -> String {
        let who = if self.provider.is_empty() || self.model.is_empty() {
            String::new()
        } else {
            format!("{}/{}", self.provider, self.model)
        };
        let mut text = if who.is_empty() {
            self.phase.clone()
        } else {
            format!("{}: {who}", self.phase)
        };
        text.push_str(&format!(" · {}", fmt_bytes(self.bytes)));
        if self.est_tok > 0 {
            text.push_str(&format!(" ≈ {} tok", fmt_tokens(self.est_tok)));
        }
        if self.attempt > 1 {
            text.push_str(&format!(" · attempt {}", self.attempt));
        }
        if self.fallback {
            text.push_str(" · fallback");
        }
        if self.ttft_ms > 0 {
            text.push_str(&format!(" · ttft {:.1}s", self.ttft_ms as f64 / 1000.0));
        }
        if !self.error.is_empty() {
            text.push_str(" · error: ");
            text.push_str(&truncate(&self.error, error_max_chars));
        }
        text
    }
}

/// The first `max` characters of `s`, ending in "…" when cut; `max` 0
/// keeps the whole text.
fn truncate(s: &str, max: usize) -> String {
    if max == 0 || s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

/// The byte count in its largest unit: whole B below a KiB, KB below a
/// MiB, MB above — one decimal place when fractional, never GB (a
/// route's reply stays far below one).
fn fmt_bytes(n: i64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let (tenths, unit) = if n < 1024 * 1024 {
        ((n * 10 + 512) / 1024, "KB")
    } else {
        ((n * 10 + 1024 * 512) / (1024 * 1024), "MB")
    };
    if tenths % 10 == 0 {
        format!("{} {unit}", tenths / 10)
    } else {
        format!("{}.{} {unit}", tenths / 10, tenths % 10)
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
    fn every_phase_renders_raw() {
        assert_eq!(route("started").line(0), "started · 0 B");
        assert_eq!(route("attempt").line(0), "attempt · 0 B");
        assert_eq!(route("responding").line(0), "responding · 0 B");
        assert_eq!(route("attempt_done").line(0), "attempt_done · 0 B");
        assert_eq!(route("done").line(0), "done · 0 B");
        assert_eq!(route("dropped").line(0), "dropped · 0 B");
    }

    #[test]
    fn who_is_named() {
        let mut r = route("attempt");
        r.provider = "sensenova".into();
        r.model = "glm-5.3".into();
        assert_eq!(r.line(0), "attempt: sensenova/glm-5.3 · 0 B");
    }

    #[test]
    fn bytes_stay_and_tokens_join() {
        let mut r = route("responding");
        r.provider = "p".into();
        r.model = "m".into();
        r.bytes = 123;
        assert_eq!(r.line(0), "responding: p/m · 123 B");
        r.est_tok = 50;
        assert_eq!(r.line(0), "responding: p/m · 123 B ≈ 50 tok");
        r.est_tok = 2300;
        assert_eq!(r.line(0), "responding: p/m · 123 B ≈ 2.3k tok");
    }

    #[test]
    fn byte_units() {
        assert_eq!(fmt_bytes(0), "0 B");
        assert_eq!(fmt_bytes(123), "123 B");
        assert_eq!(fmt_bytes(1023), "1023 B");
        assert_eq!(fmt_bytes(1024), "1 KB");
        assert_eq!(fmt_bytes(1536), "1.5 KB");
        assert_eq!(fmt_bytes(13452), "13.1 KB");
        assert_eq!(fmt_bytes(1024 * 1024 - 1), "1024 KB");
        assert_eq!(fmt_bytes(1024 * 1024), "1 MB");
        assert_eq!(fmt_bytes(2_300_000), "2.2 MB");
        // never GB: a big count stays in MB
        assert_eq!(fmt_bytes(3 * 1024 * 1024 * 1024), "3072 MB");
    }

    #[test]
    fn attempt_and_fallback_only_on_retry() {
        let mut r = route("attempt");
        r.attempt = 1;
        assert_eq!(r.line(0), "attempt · 0 B");
        r.phase = "attempt_done".into();
        r.attempt = 2;
        r.fallback = true;
        r.ttft_ms = 820;
        assert_eq!(
            r.line(0),
            "attempt_done · 0 B · attempt 2 · fallback · ttft 0.8s"
        );
    }

    #[test]
    fn the_error_is_told_and_truncated() {
        let mut r = route("attempt_done");
        r.error = "quota used up".into();
        assert_eq!(r.line(0), "attempt_done · 0 B · error: quota used up");
        assert_eq!(r.line(8), "attempt_done · 0 B · error: quota us…");
        // a text within the limit is kept whole
        r.error = "denied".into();
        assert_eq!(r.line(8), "attempt_done · 0 B · error: denied");
        // multibyte text is cut by characters, not bytes
        r.error = "供应商拒绝了这个请求".into();
        assert_eq!(r.line(3), "attempt_done · 0 B · error: 供应商…");
    }

    #[test]
    fn token_counts() {
        assert_eq!(fmt_tokens(999), "999");
        assert_eq!(fmt_tokens(1400), "1.4k");
        assert_eq!(fmt_tokens(43008), "43k");
        assert_eq!(fmt_tokens(2_300_000), "2.3m");
    }
}
