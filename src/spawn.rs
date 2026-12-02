//! `ensure` — start the daemon if it isn't running.
//!
//! The daemon is spawned from this very executable with stdio to files,
//! so nothing ties its lifetime to the process that started it: the
//! caller (the bare command, a `restart`) exits immediately, the daemon
//! reparents to init and keeps running. The status line calls the bare
//! command every second, so its `ensure` is the watchdog: a daemon the
//! reaper took comes back within a second, on its own.

use crate::lock;
use crate::logging;
use std::fs::{self, OpenOptions};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

/// A log past this size is truncated before the daemon takes it over —
/// history is disposable; an unbounded append would eat the disk.
const LOG_MAX_BYTES: u64 = 10 * 1024 * 1024;

pub fn ensure(state: &Path) -> ExitCode {
    if lock::is_running(state) {
        return ExitCode::SUCCESS;
    }
    if let Err(e) = fs::create_dir_all(state) {
        eprintln!("cannot create state dir {}: {e}", state.display());
        return ExitCode::FAILURE;
    }
    let log = state.join("log.jsonl");
    if let Ok(meta) = fs::metadata(&log) {
        if meta.len() > LOG_MAX_BYTES {
            if let Ok(f) = OpenOptions::new().write(true).open(&log) {
                let _ = f.set_len(0); // keeps the inode
            }
        }
    }
    let stderr = match OpenOptions::new().append(true).create(true).open(&log) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("cannot open {}: {e}", log.display());
            return ExitCode::FAILURE;
        }
    };
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("cannot resolve own executable: {e}");
            return ExitCode::FAILURE;
        }
    };
    // The daemon's own lock check is the second gate: a race of two
    // ensures ends with one daemon, the loser exiting cleanly.
    let child = Command::new(exe)
        .arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr))
        .spawn();
    match child {
        Ok(c) => {
            logging::log("daemon spawned", &[("pid", &c.id().to_string())]);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("cannot spawn daemon: {e}");
            ExitCode::FAILURE
        }
    }
}
