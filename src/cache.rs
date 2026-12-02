//! The shared cache: the daemon writes every session's line, the bare
//! command reads its own.
//!
//! Format (the bash script's, kept: a line feed is impossible in the
//! rendered text, so the file is line-oriented for free):
//!
//! ```text
//! <write unix millis>
//! <session id><TAB><text>
//! ...
//! ```
//!
//! Writes go through temp-and-rename, so a reader sees the old file or
//! the new one, never a half of either. The first line's timestamp is the
//! freshness verdict: a line older than the config's stale_after_s reads
//! as absent (the daemon died, or the gateway is unreachable — nothing
//! stays on the bar from a turn already over).

use std::io::{BufRead, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Every session's line, in file order. `None` when the cache is absent,
/// unreadable or stale: the caller renders nothing.
pub fn read(state: &Path, stale_after_s: u64) -> Option<Vec<(String, String)>> {
    let f = std::fs::File::open(state.join("sessions.tsv")).ok()?;
    let mut lines = std::io::BufReader::new(f).lines();
    let stamp = lines.next()?.ok()?;
    let age = now_ms().saturating_sub(stamp.parse::<u64>().ok()?);
    if age > stale_after_s * 1000 {
        return None;
    }
    let mut out = Vec::new();
    for line in lines {
        let line = line.ok()?;
        if let Some((session, text)) = line.split_once('\t') {
            if !session.is_empty() && !text.is_empty() {
                out.push((session.to_string(), text.to_string()));
            }
        }
    }
    Some(out)
}

/// The bare command's whole read: its session's line, if any. The
/// staleness window is the daemon's own, told through the state dir.
pub fn read_line(state: &Path, session: &str) -> Option<String> {
    let stale = stale_after_s(state);
    read(state, stale).and_then(|rows| {
        rows.into_iter()
            .find(|(s, _)| s == session)
            .map(|(_, text)| text)
    })
}

/// The daemon's write: whole file, temp-and-rename.
pub fn write(state: &Path, rows: &[(String, String)]) -> std::io::Result<()> {
    let tmp = state.join(".sessions.tsv.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        writeln!(f, "{}", now_ms())?;
        for (session, text) in rows {
            writeln!(f, "{session}\t{text}")?;
        }
        f.sync_all()?;
    }
    std::fs::rename(&tmp, state.join("sessions.tsv"))
}

/// The staleness window the daemon runs with, told to the bare command
/// through the state dir: the daemon writes its config's value beside
/// the cache, the bare command reads it (20 s until it does).
pub const DEFAULT_STALE_AFTER_S: u64 = 20;

pub fn stale_after_s(state: &Path) -> u64 {
    std::fs::read_to_string(state.join("stale"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(DEFAULT_STALE_AFTER_S)
}

pub fn write_stale_after_s(state: &Path, secs: u64) {
    let _ = std::fs::write(state.join("stale"), secs.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_then_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let rows = vec![("s1".to_string(), "streaming: p/m · 1.2k tok".to_string())];
        write(dir.path(), &rows).unwrap();
        assert_eq!(
            read_line(dir.path(), "s1"),
            Some("streaming: p/m · 1.2k tok".to_string())
        );
        assert_eq!(read_line(dir.path(), "s2"), None);
    }

    #[test]
    fn a_bogus_stamp_reads_absent() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path()).unwrap();
        std::fs::write(dir.path().join("sessions.tsv"), "bogus\ns1\ttext\n").unwrap();
        assert_eq!(read_line(dir.path(), "s1"), None);
    }

    #[test]
    fn an_old_stamp_reads_absent() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path()).unwrap();
        // written before the unix epoch would be; certainly stale
        std::fs::write(dir.path().join("sessions.tsv"), "1000\ns1\ttext\n").unwrap();
        assert_eq!(read_line(dir.path(), "s1"), None);
    }
}
