//! The gateway's own state, for the line a session shows before its first
//! request: today's usage and every account's quota line.
//!
//! It is read when a session first asks and has no line, and once when the
//! daemon starts — never polled. These numbers greet a session; they are
//! not a reading that has to stay true a second later. A new session asks
//! again, so a long-lived daemon still answers with the gateway's current
//! numbers.
//!
//! The line is the user's: `placeholder` in config.toml is a template, and
//! the variables are `{calls}`, `{errors}`, `{cost}`, `{sessions}` and
//! `{accounts}`. A segment (a piece between ` · `) with a variable the
//! gateway didn't answer is dropped whole, so an unreachable gateway reads
//! as nothing rather than as holes.

use crate::sse;
use serde::Deserialize;
use std::time::Duration;

/// The shipped `placeholder`: what a session reads before its first request.
pub const DEFAULT_PLACEHOLDER: &str = "magpie · {calls} calls · {cost} · {accounts}";

/// How long the two reads may take together: a session's first status line
/// waits on them, so they are bounded like a status line's own budget.
const WITHIN: Duration = Duration::from_secs(3);

/// What the gateway told, when it answered: today's usage, and the quota
/// line its status line prints. Each is None when that read failed, and
/// the variables made from it are then unread.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub usage: Option<Today>,
    pub accounts: Option<String>,
}

/// The top of `/v1/magpie/usage?period=today` — the figures a greeting
/// uses, not the per-session and per-model breakdowns it also carries.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Today {
    pub calls: i64,
    pub errors: i64,
    pub cost: f64,
    #[serde(rename = "sessionCount")]
    pub session_count: i64,
}

/// Read the gateway's state: today's usage and the status line, each
/// read on its own so one failure doesn't lose the other.
pub fn fetch(base: &str, key: &str) -> Status {
    let usage = sse::get(&format!("{base}/v1/magpie/usage?period=today"), key, WITHIN)
        .and_then(|text| serde_json::from_str::<Today>(&text).ok());
    let accounts = sse::get(&format!("{base}/v1/magpie/statusline"), key, WITHIN)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty());
    Status { usage, accounts }
}

/// Whether a template asks for anything the gateway knows: false for one
/// with no variable, which is its own text and needs no read.
pub fn wants(template: &str) -> bool {
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            return false;
        };
        if matches!(
            &rest[open + 1..open + close],
            "calls" | "errors" | "cost" | "sessions" | "accounts"
        ) {
            return true;
        }
        rest = &rest[open + close + 1..];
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

/// One segment filled in. None when it names a variable the gateway
/// didn't answer: the segment goes with it. A name that isn't a variable
/// is left as written, so a typo stays visible.
fn segment(text: &str, status: Option<&Status>) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            out.push_str(rest);
            return Some(out);
        };
        let close = open + close;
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
/// inner None for one the gateway didn't answer.
fn variable(name: &str, status: Option<&Status>) -> Option<Option<String>> {
    let known = matches!(name, "calls" | "errors" | "cost" | "sessions" | "accounts");
    if !known {
        return None;
    }
    let Some(status) = status else {
        return Some(None); // a variable, but nothing was read to fill it
    };
    let usage = status.usage.as_ref();
    Some(match name {
        "calls" => usage.map(|u| u.calls.to_string()),
        "errors" => usage.map(|u| u.errors.to_string()),
        "cost" => usage.map(|u| format!("${:.2}", u.cost)),
        "sessions" => usage.map(|u| u.session_count.to_string()),
        "accounts" => status.accounts.clone(),
        _ => unreachable!(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> Status {
        Status {
            usage: Some(Today {
                calls: 557,
                errors: 3,
                cost: 1.2487,
                session_count: 9,
            }),
            accounts: Some("workbuddy 阿白 Credits 60% | trae-cn Benny* Credits 87%".into()),
        }
    }

    #[test]
    fn the_shipped_placeholder_names_the_usage_and_the_accounts() {
        assert_eq!(
            render(DEFAULT_PLACEHOLDER, Some(&status())),
            "magpie · 557 calls · $1.25 · workbuddy 阿白 Credits 60% | trae-cn Benny* Credits 87%"
        );
    }

    #[test]
    fn every_variable_is_filled() {
        let st = status();
        assert_eq!(
            render("{calls}/{errors}/{sessions} {cost}", Some(&st)),
            "557/3/9 $1.25"
        );
    }

    #[test]
    fn a_segment_whose_value_is_missing_is_dropped() {
        // no usage read: its segments go, the accounts' stays
        let st = Status {
            usage: None,
            accounts: Some("trae-cn Benny* Credits 87%".into()),
        };
        assert_eq!(
            render(DEFAULT_PLACEHOLDER, Some(&st)),
            "magpie · trae-cn Benny* Credits 87%"
        );
        // nothing read at all: the segments with variables go whole, and
        // only the template's literal words stay
        assert_eq!(
            render(DEFAULT_PLACEHOLDER, Some(&Status::default())),
            "magpie"
        );
        assert_eq!(render(DEFAULT_PLACEHOLDER, None), "magpie");
        assert_eq!(render("{calls} · {cost}", None), "");
    }

    #[test]
    fn a_template_without_variables_is_its_own_text() {
        assert_eq!(render("idle", Some(&status())), "idle");
        assert_eq!(render("idle", None), "idle");
        assert_eq!(render("", Some(&status())), "");
    }

    #[test]
    fn a_name_that_is_no_variable_stays_written() {
        assert_eq!(render("x {nope} y", Some(&status())), "x {nope} y");
    }

    #[test]
    fn only_a_template_with_a_variable_asks_for_a_read() {
        assert!(wants(DEFAULT_PLACEHOLDER));
        assert!(wants("{accounts}"));
        assert!(!wants("idle"));
        assert!(!wants(""));
        assert!(!wants("{nope}"));
    }

    #[test]
    fn the_usage_read_is_parsed_from_the_gateways_json() {
        let text = r#"{"period":"today","calls":557,"errors":3,"cost":1.2487,
            "sessionCount":9,"series":[],"sessions":[{"id":"x"}]}"#;
        let today: Today = serde_json::from_str(text).unwrap();
        assert_eq!(today.calls, 557);
        assert_eq!(today.errors, 3);
        assert_eq!(today.cost, 1.2487);
        assert_eq!(today.session_count, 9);
        // a payload missing a figure reads it as none of it, not an error
        let sparse: Today = serde_json::from_str(r#"{"calls":1}"#).unwrap();
        assert_eq!(
            (sparse.calls, sparse.cost, sparse.session_count),
            (1, 0.0, 0)
        );
    }
}
