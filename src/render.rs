//! The text of one session's line, from the feed's routes.
//!
//! The line leads with the gateway's own phase, untranslated, then what
//! the patch tells: the byte count always, the estimated tokens once the
//! gateway has learned a rate, the attempt and fallback only once a retry
//! has happened, the time to first content, the generation rate and the
//! request's total time once the gateway reports them, the request's
//! purpose when the gateway names one, and the last try's error.
//! A finished request keeps its line: it stays until the session's next
//! request replaces it.
//!
//! ```text
//! started · 0 B
//! attempt: sensenova/glm-5.3 · 0 B
//! responding: sensenova/glm-5.3 · 12.1 KB ≈ 234 tok · ttft 1.9s
//! attempt_done: trae-cn/deepseek · 21.5 KB ≈ 480 tok · attempt 2 · fallback · ttft 0.8s · 152 tok/s · total 2.8s · error: quota used up
//! done: sensenova/glm-5.3 · 12.1 KB ≈ 234 tok · ttft 1.9s · 162 tok/s · total 3.4s
//! done (compact): sensenova/glm-5.3 · 12.1 KB ≈ 234 tok · ttft 1.9s · 162 tok/s · total 3.4s
//! ```

use serde::Deserialize;

/// One route as the patched gateway tells it: its id, which session, the
/// phase, the request's purpose, the last try's vendor/model, its error,
/// its failure flag, and the running totals.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Route {
    pub id: String,
    pub session: String,
    pub kind: String,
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
    pub ms: i64,
    pub failed: bool,
    pub error: String,
}

impl Route {
    /// The line's text: `<phase>[(<kind>)][: <provider/model>] · N B
    /// [≈ T tok][· attempt N · fallback][· ttft Xs][· R tok/s][· total Xs]
    /// [· error: <text>]`. `error_max_chars` truncates the error text, 0
    /// for none.
    pub fn line(&self, error_max_chars: usize) -> String {
        let who = if self.provider.is_empty() || self.model.is_empty() {
            String::new()
        } else {
            format!("{}/{}", self.provider, self.model)
        };
        let mut text = self.phase.clone();
        if !self.kind.is_empty() {
            text.push_str(&format!(" ({})", self.kind));
        }
        if !who.is_empty() {
            text.push_str(&format!(": {who}"));
        }
        text.push_str(&format!(" · {}", fmt_bytes(self.bytes)));
        if self.est_tok > 0 {
            text.push_str(&format!(" ≈ {} tok", self.est_tok));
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
        if let Some(rate) = self.tok_rate() {
            text.push_str(&format!(" · {rate} tok/s"));
        }
        if self.ms > 0 {
            text.push_str(&format!(" · total {}", fmt_secs(self.ms)));
        }
        if !self.error.is_empty() {
            text.push_str(" · error: ");
            text.push_str(&truncate(&self.error, error_max_chars));
        }
        text
    }

    /// The generation rate in tokens per second: the estimate over the
    /// time spent after the first content. None without a streamed
    /// reply — a non-streamed one reports neither a ttft nor a rate.
    fn tok_rate(&self) -> Option<i64> {
        let gen_ms = self.ms - self.ttft_ms;
        if self.est_tok <= 0 || self.ttft_ms <= 0 || gen_ms <= 0 {
            return None;
        }
        let rate = (self.est_tok as f64 * 1000.0 / gen_ms as f64).round() as i64;
        (rate > 0).then_some(rate)
    }

    /// Whether this event may take over the session's line. Only a route
    /// that has shown a reply (a ttft or a token estimate) or failed may:
    /// a quiet success or an agent-canceled call is a non-streamed helper
    /// — Claude Code's title generation and the like — and its line would
    /// only push the last real reply's totals off the status line. The
    /// gateway's `failed` already leaves cancellations out (a real error
    /// sets it, a canceled try does not), so bare error text does not
    /// count; a cancel of a reply that was already shown still changes
    /// its line, because that route is on it.
    pub fn worth_showing(&self) -> bool {
        self.ttft_ms > 0 || self.est_tok > 0 || self.failed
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

/// A duration in seconds: one decimal below a minute, minutes and whole
/// seconds above (a long request's total reads better as "1m 05s").
fn fmt_secs(ms: i64) -> String {
    if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{}m {:02}s", ms / 60_000, (ms % 60_000) / 1000)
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
        // the token count stays a raw number, never abbreviated
        r.est_tok = 2300;
        assert_eq!(r.line(0), "responding: p/m · 123 B ≈ 2300 tok");
    }

    #[test]
    fn the_done_line_keeps_its_totals() {
        let mut r = route("done");
        r.provider = "workbuddy".into();
        r.model = "deepseek-v4.1-flash".into();
        r.bytes = 49_459;
        r.est_tok = 658;
        r.ttft_ms = 2685;
        r.ms = 6755;
        assert_eq!(
            r.line(0),
            "done: workbuddy/deepseek-v4.1-flash · 48.3 KB ≈ 658 tok · ttft 2.7s · 162 tok/s · total 6.8s"
        );
    }

    #[test]
    fn a_non_streamed_done_line_tells_what_it_has() {
        // a non-streamed request: no ttft, no token estimate, no rate —
        // the byte count and the total time are what the gateway knows
        let mut r = route("done");
        r.provider = "workbuddy".into();
        r.model = "deepseek-v4.1-flash".into();
        r.bytes = 1252;
        r.ms = 2490;
        assert_eq!(
            r.line(0),
            "done: workbuddy/deepseek-v4.1-flash · 1.2 KB · total 2.5s"
        );
    }

    #[test]
    fn the_kind_is_named_between_phase_and_who() {
        let mut r = route("done");
        r.kind = "compact".into();
        assert_eq!(r.line(0), "done (compact) · 0 B");
        r.provider = "p".into();
        r.model = "m".into();
        assert_eq!(r.line(0), "done (compact): p/m · 0 B");
    }

    #[test]
    fn no_rate_or_total_without_a_finished_stream() {
        let mut r = route("responding");
        r.est_tok = 500;
        r.ttft_ms = 800;
        // ms still 0: the request has not finished
        assert_eq!(r.line(0), "responding · 0 B ≈ 500 tok · ttft 0.8s");
        // ms equals ttft: no time spent generating, no meaningful rate
        r.ms = 800;
        assert_eq!(
            r.line(0),
            "responding · 0 B ≈ 500 tok · ttft 0.8s · total 0.8s"
        );
    }

    #[test]
    fn secs_read_as_seconds_then_minutes() {
        assert_eq!(fmt_secs(0), "0.0s");
        assert_eq!(fmt_secs(2490), "2.5s");
        assert_eq!(fmt_secs(59_949), "59.9s");
        assert_eq!(fmt_secs(60_000), "1m 00s");
        assert_eq!(fmt_secs(65_000), "1m 05s");
        assert_eq!(fmt_secs(6_755_000), "112m 35s");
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
}
