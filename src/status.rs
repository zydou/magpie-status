//! The gateway's own state, for the line a session shows before its first
//! request: the tokens spent, and what they cost, over the last 1, 7, 30,
//! 60 and 90 calendar days.
//!
//! It is read when a session first asks and has no line — one request for
//! the whole 90-day series, never polled. These numbers greet a session;
//! they are not a reading that has to stay true a second later. A new
//! session asks again, so a long-lived daemon still answers with the
//! gateway's current numbers.
//!
//! The line is the user's: `placeholder` in config.toml is a template, and
//! the variables are `{1d}`, `{7d}`, `{30d}`, `{60d}` and `{90d}`, each a
//! window's tokens and cost (`7d 1122.8M Tokens $112.9`). Tokens read in
//! millions to one decimal, or in billions to two past a thousand
//! millions. A segment (a piece between ` · `) with a variable the gateway
//! didn't answer is dropped whole, so an unreachable gateway reads as
//! nothing rather than as holes.

use crate::sse;
use serde::Deserialize;
use std::time::Duration;

/// The shipped `placeholder` template: what a session reads before its
/// first request, unless a config names its own under
/// `[style.placeholder] template`.
pub const DEFAULT_PLACEHOLDER: &str = "magpie · {1d} / {7d} / {30d} / {60d} / {90d}";

/// The one read, and the window it covers: 90 days back from now, which
/// the gateway buckets by calendar day. `last:` takes hours, so 90 days is
/// 2160 hours; a longer window would switch to weeks and lose the days.
const PERIOD: &str = "last:2160h";

/// How long the read may take: a session's first status line waits on it,
/// so it is bounded like a status line's own budget. The 90-day ledger is
/// a quarter of a megabyte, and the gateway builds it in 1.7–4.1 s under
/// load, so a 3 s budget failed the read often enough to leave the first
/// line as bare `magpie`.
const WITHIN: Duration = Duration::from_secs(5);

/// What the gateway told, when it answered: its usage ledger, day by day.
/// None when the read failed, and the variables made from it are then
/// unread.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub usage: Option<Usage>,
}

/// The gateway's usage ledger, oldest first. Each point is one calendar
/// day; a day with no traffic is zeros, so a short log still sums.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Usage {
    pub series: Vec<Point>,
}

/// One day's totals — the three token figures a window sums, and its cost.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Point {
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cost: f64,
}

/// Read the gateway's usage: the last 90 days of daily points, in one
/// request.
pub fn fetch(base: &str, key: &str) -> Status {
    let usage = sse::get(
        &format!("{base}/v1/magpie/usage?period={PERIOD}"),
        key,
        WITHIN,
    )
    .and_then(|text| serde_json::from_str::<Usage>(&text).ok());
    Status { usage }
}

/// The days a variable names: None for a name that isn't a window.
fn window_days(name: &str) -> Option<u32> {
    Some(match name {
        "1d" => 1,
        "7d" => 7,
        "30d" => 30,
        "60d" => 60,
        "90d" => 90,
        _ => return None,
    })
}

/// Whether a template asks for anything the gateway knows: false for one
/// with no variable, which is its own text and needs no read.
pub fn wants(template: &str) -> bool {
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let Some(rel) = rest[open..].find('}') else {
            return false;
        };
        let close = open + rel;
        if window_days(&rest[open + 1..close]).is_some() {
            return true;
        }
        rest = &rest[close + 1..];
    }
    false
}

/// The placeholder's text: the template's segments with their variables
/// filled, and a segment whose variable went unanswered dropped whole. A
/// template with no variables is its own text.
pub fn render(template: &str, status: Option<&Status>) -> String {
    let mut out = String::new();
    for piece in template.split(" · ") {
        let Some(text) = segment(piece, status) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str(" · ");
        }
        out.push_str(&text);
    }
    out
}

/// A template's windows filled, without the placeholder's own segment
/// rule: the words around an unread variable stay, and the variable
/// reads empty — a `fields` template owns its whole shape. `{placeholder}`
/// is the greeting's own rendered text, whole.
pub fn render_template(template: &str, status: Option<&Status>) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let Some(rel) = rest[open..].find('}') else {
            out.push_str(rest);
            return out;
        };
        let close = open + rel;
        let name = &rest[open + 1..close];
        out.push_str(&rest[..open]);
        if name == "placeholder" {
            out.push_str(&render(DEFAULT_PLACEHOLDER, status));
        } else {
            match variable(name, status) {
                None => out.push_str(&rest[open..=close]), // not a variable: stays written
                Some(None) => {}                           // a window, but nothing read
                Some(Some(value)) => out.push_str(&value),
            }
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

/// One segment filled in. None when it names a variable the gateway
/// didn't answer: the segment goes with it. A name that isn't a variable
/// is left as written, so a typo stays visible.
fn segment(text: &str, status: Option<&Status>) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let Some(rel) = rest[open..].find('}') else {
            out.push_str(rest);
            return Some(out);
        };
        let close = open + rel;
        let name = &rest[open + 1..close];
        out.push_str(&rest[..open]);
        match variable(name, status) {
            None => out.push_str(&rest[open..=close]),
            Some(None) => return None,
            Some(Some(value)) => out.push_str(&value),
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// A variable's value: the outer None for a name that isn't one, the
/// inner None for one the gateway didn't answer. The inner None is only
/// the placeholder's own segment rule (the segment goes whole); a
/// `fields` template fills what it can.
pub fn variable(name: &str, status: Option<&Status>) -> Option<Option<String>> {
    let days = window_days(name)?;
    let Some(usage) = status.and_then(|s| s.usage.as_ref()) else {
        return Some(None); // a window, but nothing was read to fill it
    };
    Some(Some(usage.window(days)))
}

impl Usage {
    /// The last `days` calendar days, summed and worded for the line:
    /// `7d 1122.8M Tokens $112.9`. Tokens are input, output and cache
    /// reads — the three the gateway bills a call's context from. A log
    /// shorter than the window sums the days it has.
    fn window(&self, days: u32) -> String {
        let start = self.series.len().saturating_sub(days as usize);
        let mut tokens = 0i64;
        let mut cost = 0.0;
        for point in &self.series[start..] {
            tokens += point.input + point.output + point.cache_read;
            cost += point.cost;
        }
        format!(
            "{days}d {} Tokens ${}",
            amount(tokens),
            trimmed(format!("{cost:.1}"))
        )
    }
}

/// A token count as the line words it: millions to one decimal, and
/// billions to two once the millions figure would read 1000.0 or more —
/// the same value in a unit whose decimals still say something.
fn amount(tokens: i64) -> String {
    let millions = tokens as f64 / 1e6;
    if (millions * 10.0).round() >= 10_000.0 {
        format!("{}B", trimmed(format!("{:.2}", tokens as f64 / 1e9)))
    } else {
        format!("{}M", trimmed(format!("{millions:.1}")))
    }
}

/// A fixed-decimal number with its trailing zeros — and a decimal point
/// left bare — taken off: `236.0` reads `236`, `1.10` reads `1.1`, and
/// `1.00` reads `1`. A number with no decimal point is left alone.
fn trimmed(number: String) -> String {
    if !number.contains('.') {
        return number;
    }
    let bare = number.trim_end_matches('0');
    bare.strip_suffix('.').unwrap_or(bare).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A day of steady use: 1.2M tokens, $1.
    fn day() -> Point {
        Point {
            input: 1_000_000,
            output: 100_000,
            cache_read: 100_000,
            cost: 1.0,
        }
    }

    fn status(days: usize) -> Status {
        Status {
            usage: Some(Usage {
                series: vec![day(); days],
            }),
        }
    }

    /// A day of heavy use: 12M tokens, $10.
    fn heavy() -> Point {
        Point {
            input: 10_000_000,
            output: 1_000_000,
            cache_read: 1_000_000,
            cost: 10.0,
        }
    }

    #[test]
    fn the_shipped_placeholder_names_every_window() {
        assert_eq!(
            render(DEFAULT_PLACEHOLDER, Some(&status(91))),
            "magpie · 1d 1.2M Tokens $1 / 7d 8.4M Tokens $7 / 30d 36M Tokens $30 / 60d 72M Tokens $60 / 90d 108M Tokens $90"
        );
    }

    #[test]
    fn a_billion_tokens_read_in_billions() {
        let st = Status {
            usage: Some(Usage {
                series: vec![heavy(); 91],
            }),
        };
        assert_eq!(
            render("{1d} / {90d}", Some(&st)),
            "1d 12M Tokens $10 / 90d 1.08B Tokens $900"
        );
    }

    #[test]
    fn the_switch_to_billions_goes_by_the_millions_that_would_show() {
        // 999.9M still reads in millions; 999.95M would read 1000.0M, so
        // it is a billion to two decimals instead
        assert_eq!(amount(999_940_000), "999.9M");
        assert_eq!(amount(999_950_000), "1B");
        assert_eq!(amount(1_000_000_000), "1B");
        assert_eq!(amount(0), "0M");
    }

    #[test]
    fn a_trailing_zero_is_dropped() {
        // the line keeps the decimals that say something and drops the
        // ones that don't: 236.0 reads 236, 1.10 reads 1.1, 1.00 reads 1
        assert_eq!(trimmed("236.0".into()), "236");
        assert_eq!(trimmed("1.10".into()), "1.1");
        assert_eq!(trimmed("1.00".into()), "1");
        assert_eq!(trimmed("1.08".into()), "1.08");
        assert_eq!(trimmed("112.9".into()), "112.9");
        assert_eq!(trimmed("0".into()), "0");
        assert_eq!(trimmed("900".into()), "900");
    }

    #[test]
    fn every_window_is_filled() {
        assert_eq!(
            render("{1d} {7d} {30d} {60d} {90d}", Some(&status(91))),
            "1d 1.2M Tokens $1 7d 8.4M Tokens $7 30d 36M Tokens $30 60d 72M Tokens $60 90d 108M Tokens $90"
        );
    }

    #[test]
    fn a_short_series_sums_the_days_it_has() {
        assert_eq!(
            render("{30d} / {90d}", Some(&status(5))),
            "30d 6M Tokens $5 / 90d 6M Tokens $5"
        );
    }

    #[test]
    fn a_segment_whose_value_is_missing_is_dropped() {
        // the read answered with no series: the windows are zero, not
        // unread — an empty ledger is an answer
        let empty = Status {
            usage: Some(Usage::default()),
        };
        assert_eq!(
            render(DEFAULT_PLACEHOLDER, Some(&empty)),
            "magpie · 1d 0M Tokens $0 / 7d 0M Tokens $0 / 30d 0M Tokens $0 / 60d 0M Tokens $0 / 90d 0M Tokens $0"
        );
        // nothing read at all: the segments with variables go whole, and
        // only the template's literal words stay
        assert_eq!(
            render(DEFAULT_PLACEHOLDER, Some(&Status::default())),
            "magpie"
        );
        assert_eq!(render(DEFAULT_PLACEHOLDER, None), "magpie");
        assert_eq!(render("{1d} · {7d}", None), "");
    }

    #[test]
    fn a_template_without_variables_is_its_own_text() {
        assert_eq!(render("idle", Some(&status(91))), "idle");
        assert_eq!(render("idle", None), "idle");
        assert_eq!(render("", Some(&status(91))), "");
    }

    #[test]
    fn a_name_that_is_no_variable_stays_written() {
        assert_eq!(render("x {nope} y", Some(&status(91))), "x {nope} y");
        assert_eq!(render("x {calls} y", Some(&status(91))), "x {calls} y");
    }

    #[test]
    fn only_a_template_with_a_window_asks_for_a_read() {
        assert!(wants(DEFAULT_PLACEHOLDER));
        assert!(wants("{90d}"));
        assert!(!wants("idle"));
        assert!(!wants(""));
        assert!(!wants("{nope}"));
        assert!(!wants("{calls}"));
    }

    #[test]
    fn the_usage_read_is_parsed_from_the_gateways_json() {
        let text = r#"{"period":"last:2160h","bucket":"day","series":[
            {"time":"2026-12-03T07:08:05Z","input":1000000,"output":200000,"cache_read":300000,"cost":1.24},
            {"time":"2026-12-04T07:08:05Z","input":4000000,"output":500000,"cache_read":600000,"cost":2.5}]}"#;
        let usage: Usage = serde_json::from_str(text).unwrap();
        assert_eq!(usage.series.len(), 2);
        assert_eq!(usage.window(1), "1d 5.1M Tokens $2.5");
        assert_eq!(usage.window(2), "2d 6.6M Tokens $3.7");
        // a payload with no series is not a usage answer
        assert!(serde_json::from_str::<Usage>(r#"{"error":"nope"}"#).is_err());
    }
}
