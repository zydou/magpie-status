//! magpie-status — the magpie gateway's routing, live, on the status line.
//!
//! One binary, two shapes:
//!
//! * bare (no args): the status line's foreground command. Claude Code's
//!   JSON state arrives on stdin, the session's line of the daemon's
//!   shared cache goes to stdout, and that is all — a few file reads,
//!   no process, no network, ~1 ms.
//!
//! * `daemon`: the half that talks to the gateway. One SSE connection to
//!   /v1/magpie/route-events carries every phase change and — on this
//!   deployment's patched gateway — each reply's running progress, which
//!   become the shared cache the bare command reads. The bare command
//!   self-spawns the daemon when it finds it dead, so the status line's
//!   own once-a-second call is the watchdog.
//!
//! The gateway's feed is read-only-key territory: the key spends nothing
//! and reaches no model, and the daemon holds no write anywhere.

mod cache;
mod config;
mod feed;
mod lock;
mod logging;
mod render;
mod spawn;
mod sse;

use std::process::ExitCode;

fn main() -> ExitCode {
    let cmd = std::env::args().nth(1).unwrap_or_default();
    let state = config::state_dir();

    match cmd.as_str() {
        "" => status_line(&state),
        "daemon" => feed::run_daemon(&state),
        "stop" => lock::stop_cli(&state),
        "restart" => {
            let _ = lock::stop_cli(&state);
            daemon_ensure(&state)
        }
        "ensure" => daemon_ensure(&state),
        "status" => {
            if lock::is_running(&state) {
                println!(
                    "magpie-status daemon running pid={}",
                    lock::read_pid(&state).unwrap_or(0)
                );
            } else {
                println!("magpie-status daemon not running");
            }
            ExitCode::SUCCESS
        }
        "version" => {
            println!("magpie-status {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "magpie-status — the magpie gateway's routing on the status line\n\n\
                 usage: magpie-status [command]\n\n\
                 (none)    the status line's read: session's state from the shared cache\n\
                 daemon    run the SSE feed in the foreground\n\
                 ensure    start the daemon if it isn't running (no-op when it is)\n\
                 stop      stop the running daemon\n\
                 restart   stop it and start a fresh one\n\
                 status    report whether the daemon is running\n\
                 version   print the version"
            );
            ExitCode::FAILURE
        }
    }
}

/// `ensure`: start the daemon if it isn't already running. Both a CLI word
/// (a `restart`, a manual bring-up) and the bare command's watchdog path.
fn daemon_ensure(state: &std::path::Path) -> ExitCode {
    if lock::is_running(state) {
        return ExitCode::SUCCESS;
    }
    crate::spawn::ensure(state)
}

/// The bare command: read the session's line out of the shared cache.
fn status_line(state: &std::path::Path) -> ExitCode {
    let input = std::io::read_to_string(std::io::stdin()).unwrap_or_default();
    let session = match config::session_of(&input) {
        Some(s) => s,
        None => return ExitCode::SUCCESS, // no session id: nothing to say
    };
    // the cache read is the whole cost; a dead daemon is restarted after,
    // so the status line is never held up by the bring-up
    let text = cache::read_line(state, &session);
    if let Some(text) = text {
        println!("{text}");
    }
    let _ = daemon_ensure(state);
    ExitCode::SUCCESS
}
