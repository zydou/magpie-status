//! Configuration and the two state the tool keeps: the session id in
//! Claude Code's status JSON, and the directories the daemon and the bare
//! command share.

use std::path::PathBuf;

/// The configuration, read fresh by the daemon on every reconnect so a
/// change never needs a restart (htb's rule: a typo'd config is an error
/// to exit on, not a state to sit in).
#[derive(Debug)]
pub struct Config {
    pub base_url: String,
    pub key: String,
    /// Seconds a cache line may age before the daemon is considered
    /// gone and the line hidden. The SSE heartbeat is 15 s; a healthy
    /// stream refreshes at least that often.
    pub stale_after_s: u64,
}

impl Config {
    /// Load from the config dir. Both fields must be non-empty: a daemon
    /// that can't reach the gateway has nothing to be, so it exits with
    /// the key named rather than spinning.
    pub fn load(dir: &std::path::Path) -> Result<Config, String> {
        let raw = std::fs::read_to_string(dir.join("config.toml"))
            .map_err(|e| format!("cannot read {}: {e}", dir.join("config.toml").display()))?;
        let v: toml::Value =
            toml::from_str(&raw).map_err(|e| format!("config.toml is not valid TOML: {e}"))?;
        let base_url = v
            .get("base_url")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .trim_end_matches('/')
            .to_string();
        let key = v
            .get("key")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string();
        if base_url.is_empty() {
            return Err("config.toml: base_url is required — the magpie gateway's address, https://host:port".into());
        }
        if key.is_empty() {
            return Err("config.toml: key is required — a read-only gateway key (magpie gateway-key add <name> --read-only)".into());
        }
        let stale_after_s = v
            .get("stale_after_s")
            .and_then(|x| x.as_integer())
            .map(|x| x.max(3) as u64)
            .unwrap_or(20);
        Ok(Config {
            base_url,
            key,
            stale_after_s,
        })
    }
}

/// The state dir: the daemon's cache, lock and log. /run/user by
/// preference (tmpfs, gone at logout, never a shared /tmp), /tmp with
/// the uid by fallback for an environment without it (a spawned
/// daemon, a cron's). The fallback is NOT the bash script's directory:
/// that dir holds its transcript markers, and this tool never reads or
/// writes them.
pub fn state_dir() -> PathBuf {
    if let Ok(x) = std::env::var("XDG_RUNTIME_DIR") {
        if !x.is_empty() {
            return PathBuf::from(x).join("magpie-status");
        }
    }
    if let Ok(run) = std::fs::read_link(format!("/proc/self/fd")) {
        let _ = run; // no-op; the direct check below is clearer
    }
    if let Some(run) = runtime_by_uid() {
        return run.join("magpie-status");
    }
    PathBuf::from("/tmp").join(format!("magpie-status-{}", uid()))
}

/// /run/user/<uid> for this process's uid, when the env didn't say.
fn runtime_by_uid() -> Option<PathBuf> {
    let p = format!("/run/user/{}", uid());
    let meta = std::fs::metadata(&p).ok()?;
    if meta.is_dir() {
        Some(PathBuf::from(p))
    } else {
        None
    }
}

/// The config dir, beside the state (a config is read fresh each loop).
pub fn config_dir() -> PathBuf {
    if let Ok(x) = std::env::var("MAGPIE_STATUS_CONFIG_DIR") {
        if !x.is_empty() {
            return PathBuf::from(x);
        }
    }
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
        if !x.is_empty() {
            return PathBuf::from(x).join("magpie-status");
        }
    }
    home().join(".config").join("magpie-status")
}

fn home() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"))
}

fn uid() -> u32 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines().find_map(|l| {
                let rest = l.strip_prefix("Uid:\t")?;
                rest.split_whitespace().next()?.parse().ok()
            })
        })
        .unwrap_or(0)
}

/// The session id out of Claude Code's status JSON on stdin. The JSON is
/// read as text, the same forgiving regex-free scan the bash script did:
/// any whitespace between the key, the colon and the quotes is fine.
pub fn session_of(input: &str) -> Option<String> {
    let key = b"\"session_id\"";
    let bytes = input.as_bytes();
    let mut i = 0;
    while i + key.len() < bytes.len() {
        if &bytes[i..i + key.len()] == key {
            let mut j = i + key.len();
            // ws, colon, ws, quote
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= bytes.len() || bytes[j] != b':' {
                i += 1;
                continue;
            }
            j += 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= bytes.len() || bytes[j] != b'"' {
                i += 1;
                continue;
            }
            let start = j + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != b'"' && bytes[end] != b'\n' {
                end += 1;
            }
            if end < bytes.len() && bytes[end] == b'"' {
                // the gateway truncates a session id at 128; match it
                let mut s = &input[start..end];
                if s.len() > 128 {
                    s = &s[..128];
                }
                if !s.is_empty() {
                    return Some(s.to_string());
                }
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_session() {
        assert_eq!(
            session_of(r#"{"session_id":"abc-123","cwd":"/x"}"#),
            Some("abc-123".into())
        );
        // whitespace-tolerant, as the serialization style may change
        assert_eq!(
            session_of(r#"{ "session_id" : "def-456" }"#),
            Some("def-456".into())
        );
        // absent
        assert_eq!(session_of(r#"{"cwd":"/x"}"#), None);
        // a 200-char id is cut at 128, as the gateway's sessionOf does
        let long = "x".repeat(200);
        assert_eq!(
            session_of(&format!(r#"{{"session_id":"{long}"}}"#)),
            Some("x".repeat(128))
        );
    }
}
