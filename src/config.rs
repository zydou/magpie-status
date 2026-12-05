//! Configuration, and the session id in Claude Code's status JSON.

use crate::render::Style;
use crate::status::DEFAULT_PLACEHOLDER;
use serde::Deserialize;
use std::path::PathBuf;

/// The configuration, read fresh by the daemon on every reconnect so a
/// change never needs a restart (htb's rule: a typo'd config is an error
/// to exit on, not a state to sit in).
#[derive(Debug, Clone)]
pub struct Config {
    pub base_url: String,
    pub key: String,
    /// Characters of a try's error text the line keeps, 0 for all of it.
    pub error_max_chars: usize,
    /// Each line field's prefix and suffix, and the placeholder's
    /// template under `[style.placeholder]`.
    pub style: Style,
    /// The same for a subagent's line, which may show fewer fields than
    /// the session's (and has no placeholder).
    pub subagent: Style,
}

impl Config {
    /// The placeholder's template: the one a session reads before its
    /// first request — `[style.placeholder] template`, or the shipped one.
    pub fn placeholder(&self) -> &str {
        self.style
            .placeholder
            .as_deref()
            .unwrap_or(DEFAULT_PLACEHOLDER)
    }
}

/// config.toml as written: everything optional but the address and key.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Raw {
    base_url: String,
    key: String,
    error_max_chars: i64,
    style: Style,
    subagent: Option<Style>,
}

impl Config {
    /// Load from the config dir. Both fields must be non-empty: a daemon
    /// that can't reach the gateway has nothing to be, so it exits with
    /// the key named rather than spinning.
    pub fn load(dir: &std::path::Path) -> Result<Config, String> {
        let path = dir.join("config.toml");
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let v: Raw =
            toml::from_str(&raw).map_err(|e| format!("config.toml is not valid TOML: {e}"))?;
        let base_url = v.base_url.trim_end_matches('/').to_string();
        if base_url.is_empty() {
            return Err("config.toml: base_url is required — the magpie gateway's address, https://host:port".into());
        }
        if v.key.is_empty() {
            return Err("config.toml: key is required — a read-only gateway key (magpie gateway-key add <name> --read-only)".into());
        }
        Ok(Config {
            base_url,
            key: v.key,
            error_max_chars: v.error_max_chars.max(0) as usize,
            style: v.style,
            subagent: v.subagent.unwrap_or_else(Style::subagent),
        })
    }
}

/// The config dir (a config is read fresh each loop).
pub fn config_dir() -> PathBuf {
    if let Ok(x) = std::env::var("MAGPIE_STATUS_CONFIG_DIR")
        && !x.is_empty()
    {
        return PathBuf::from(x);
    }
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME")
        && !x.is_empty()
    {
        return PathBuf::from(x).join("magpie-status");
    }
    home().join(".config").join("magpie-status")
}

fn home() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"))
}

/// This process's uid. getuid(2) never fails and is the same on Linux
/// and macOS (std has no wrapper for it).
pub fn uid() -> u32 {
    unsafe extern "C" {
        fn getuid() -> u32;
    }
    // SAFETY: getuid takes no arguments, touches no memory, and always
    // returns the calling process's real uid.
    unsafe { getuid() }
}

/// The session, and the subagent line's task id when there is one, out of
/// Claude Code's JSON on stdin. The main status line's payload names only
/// the session. A `subagentStatusLine` payload carries `tasks`; ccline
/// hands each line's command its own task alone, so exactly one entry
/// names the subagent whose line is being drawn. A payload listing
/// several tasks names no line (it is not this command's shape), and
/// reads as the session's own.
pub fn request_of(input: &str) -> Option<(String, String)> {
    let value: serde_json::Value = serde_json::from_str(input).ok()?;
    let session = value
        .get("session_id")?
        .as_str()
        .filter(|s| !s.is_empty())?;
    // the gateway truncates a session id at 128; match it
    let session = session.chars().take(128).collect::<String>();
    let agent = match value.get("tasks").and_then(|t| t.as_array()) {
        Some(tasks) if tasks.len() == 1 => tasks[0]
            .get("id")
            .and_then(|id| id.as_str())
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    };
    Some((session, agent))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Field;

    #[test]
    fn the_style_is_read_and_missing_keys_keep_the_shipped_look() {
        let dir = std::env::temp_dir().join(format!("magpie-status-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("config.toml"),
            "base_url = \"https://gw.example/magpie/\"\nkey = \"k\"\n\n[style]\norder = [\"provider\", \"model\", \"bytes\"]\n\n[style.bytes]\nprefix = \"\"\n\n[style.tok]\nprefix = \" ~ \"\n",
        )
        .unwrap();
        let c = Config::load(&dir).unwrap();
        // the trailing slash of the address is trimmed, as before
        assert_eq!(c.base_url, "https://gw.example/magpie");
        assert_eq!(
            c.style.order,
            vec![Field::Provider, Field::Model, Field::Bytes]
        );
        // a given key wins; its unset sibling and the other fields keep
        // the shipped look
        assert_eq!(c.style.bytes.prefix, "");
        assert_eq!(c.style.bytes.suffix, "");
        assert_eq!(c.style.tok.prefix, " ~ ");
        let shipped = Style::default();
        // the given prefix wins, the sibling suffix keeps the shipped
        // " tok"
        assert_eq!(c.style.tok.suffix, " tok");
        assert_eq!(shipped.tok.suffix, " tok");
        assert_eq!(c.style.ttft, shipped.ttft);
        assert_eq!(c.style.provider, shipped.provider);
        assert_eq!(c.style.model, shipped.model);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn finds_the_session_and_its_subagent() {
        // the main status line: a session, no task
        assert_eq!(
            request_of(r#"{"session_id":"abc-123","cwd":"/x"}"#),
            Some(("abc-123".into(), String::new()))
        );
        // a subagent line: ccline passes that line's task alone
        assert_eq!(
            request_of(r#"{"session_id":"abc-123","tasks":[{"id":"a45f","type":"local_agent"}]}"#),
            Some(("abc-123".into(), "a45f".into()))
        );
        // several tasks name no line: the session's own is drawn
        assert_eq!(
            request_of(r#"{"session_id":"abc-123","tasks":[{"id":"a1"},{"id":"a2"}]}"#),
            Some(("abc-123".into(), String::new()))
        );
        // a task with no id names none either
        assert_eq!(
            request_of(r#"{"session_id":"abc-123","tasks":[{"type":"local_bash"}]}"#),
            Some(("abc-123".into(), String::new()))
        );
        // absent session, or not JSON at all: nothing to ask for
        assert_eq!(request_of(r#"{"cwd":"/x"}"#), None);
        assert_eq!(request_of("not json"), None);
        // a 200-char id is cut at 128, as the gateway's sessionOf does
        let long = "x".repeat(200);
        assert_eq!(
            request_of(&format!(r#"{{"session_id":"{long}"}}"#)),
            Some(("x".repeat(128), String::new()))
        );
    }

    #[test]
    fn the_subagent_style_is_its_own() {
        let dir =
            std::env::temp_dir().join(format!("magpie-status-substyle-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // no [subagent] table: the shipped subagent look, not the
        // session's; a given one wins, and [style] stays the session's
        std::fs::write(
            dir.join("config.toml"),
            "base_url = \"https://gw.example/magpie\"\nkey = \"k\"\n\n[style]\norder = [\"phase\", \"total\"]\n",
        )
        .unwrap();
        let c = Config::load(&dir).unwrap();
        assert_eq!(c.style.order, vec![Field::Phase, Field::Total]);
        assert_eq!(c.subagent.order, Style::subagent().order);
        std::fs::write(
            dir.join("config.toml"),
            "base_url = \"https://gw.example/magpie\"\nkey = \"k\"\n\n[subagent]\norder = [\"bytes\", \"tps\"]\n",
        )
        .unwrap();
        let c = Config::load(&dir).unwrap();
        assert_eq!(c.subagent.order, vec![Field::Bytes, Field::Tps]);
        assert_eq!(c.style.order, Style::default().order);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_placeholder_is_a_style_template() {
        let dir =
            std::env::temp_dir().join(format!("magpie-status-placeholder-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // nothing given: the shipped template
        std::fs::write(
            dir.join("config.toml"),
            "base_url = \"https://gw.example/magpie\"\nkey = \"k\"\n",
        )
        .unwrap();
        let c = Config::load(&dir).unwrap();
        assert_eq!(c.placeholder(), DEFAULT_PLACEHOLDER);
        assert_eq!(c.subagent.placeholder, None);
        // [style.placeholder] template: the one the session reads
        std::fs::write(
            dir.join("config.toml"),
            "base_url = \"https://gw.example/magpie\"\nkey = \"k\"\n\n[style.placeholder]\ntemplate = \"{30d} only\"\n",
        )
        .unwrap();
        let c = Config::load(&dir).unwrap();
        assert_eq!(c.placeholder(), "{30d} only");
        std::fs::remove_dir_all(&dir).ok();
    }
}
