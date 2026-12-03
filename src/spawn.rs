//! `ensure` — start the daemon if it isn't running.
//!
//! The daemon is spawned from this very executable with stdio on /dev/null,
//! so nothing ties its lifetime to the process that started it: the caller
//! (the bare command, a `restart`) exits immediately, the daemon reparents
//! to init and keeps running. The status line calls the bare command every
//! second, so its `ensure` is the watchdog: a daemon the reaper took comes
//! back within a second, on its own.

use crate::ipc;
use std::process::{Command, ExitCode, Stdio};

pub fn ensure() -> ExitCode {
    if ipc::is_running() {
        return ExitCode::SUCCESS;
    }
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("cannot resolve own executable: {e}");
            return ExitCode::FAILURE;
        }
    };
    // The daemon's own bind is the second gate: a race of two ensures
    // ends with one daemon, the loser exiting cleanly.
    match Command::new(exe)
        .arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cannot spawn daemon: {e}");
            ExitCode::FAILURE
        }
    }
}
