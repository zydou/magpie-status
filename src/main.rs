//! magpie-status — the magpie gateway's routing, live, on the status line.
//!
//! One binary, two shapes:
//!
//! * bare (no args): the status line's foreground command. Claude Code's
//!   JSON state arrives on stdin, the daemon is asked over its socket for
//!   the session's line, and that goes to stdout — one connect, no file,
//!   no network, well under a millisecond.
//!
//! * `daemon`: the half that talks to the gateway. One SSE connection to
//!   /v1/magpie/route-events carries every phase change and — on this
//!   deployment's patched gateway — each reply's running progress, kept
//!   in memory and answered over an abstract Unix socket (no file, no
//!   directory). The bare command self-spawns the daemon when it finds
//!   it dead, so the status line's own once-a-second call is the watchdog.
//!
//! The gateway's feed is read-only-key territory: the key spends nothing
//! and reaches no model. Nothing is written to disk: the daemon's state
//! lives in memory and the socket name lives in the kernel.

mod config;
mod feed;
mod ipc;
mod logging;
mod render;
mod spawn;
mod sse;
mod status;

use std::process::ExitCode;

fn main() -> ExitCode {
    let cmd = std::env::args().nth(1).unwrap_or_default();

    match cmd.as_str() {
        "" => status_line(None),
        // fields phase,provider,model — the bare command narrowed to
        // those fields, each a bare value, single-space joined, for a
        // status line that lays each field out as its own item; or a
        // template '{provider}/{model}' — the fields in it, its other
        // characters as written. Every argument after `fields` is the
        // selection, joined by spaces, so a quoted template keeps its
        // own spaces
        "fields" => {
            let selection = std::env::args().skip(2).collect::<Vec<_>>().join(" ");
            if selection.trim().is_empty() {
                eprintln!(
                    "usage: magpie-status fields <field,field,… | {{field}}/{{field}}…>\n\n\
                           fields: phase, kind, provider, model, bytes, tok, attempt, fallback,\n\
                           ttft, tps, total, error, placeholder, account, seatUser, wire,\n\
                           upstream, effort, tier, restWhy, restUntil, inTok, outTok,\n\
                           cacheRead, cacheWrite, group, rule, client"
                );
                ExitCode::FAILURE
            } else {
                status_line(Some(&selection))
            }
        }
        "daemon" => feed::run_daemon(),
        "stop" => {
            if ipc::stop() {
                println!("magpie-status daemon stopped");
                ExitCode::SUCCESS
            } else {
                eprintln!("magpie-status daemon did not exit in 5 s");
                ExitCode::FAILURE
            }
        }
        "restart" => {
            ipc::stop();
            daemon_ensure()
        }
        "ensure" => daemon_ensure(),
        "status" => {
            match ipc::pid() {
                Some(pid) => println!("magpie-status daemon running pid={pid}"),
                None => println!("magpie-status daemon not running"),
            }
            if let Some(logs) = ipc::logs()
                && !logs.is_empty()
            {
                println!("{logs}");
            }
            ExitCode::SUCCESS
        }
        "version" | "--version" => {
            println!("magpie-status {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "magpie-status — the magpie gateway's routing on the status line\n\n\
                 usage: magpie-status [command]\n\n\
                 (none)    the status line's read: the session's line, from the daemon\n\
                 fields    the same read, narrowed to the fields named: bare values,\n\
                           single-space joined (fields phase,provider,model), or a\n\
                           template of them (fields '{{provider}}/{{model}}')\n\
                 daemon    run the SSE feed in the foreground\n\
                 ensure    start the daemon if it isn't running (no-op when it is)\n\
                 stop      stop the running daemon\n\
                 restart   stop it and start a fresh one\n\
                 status    report whether the daemon is running, and its recent log\n\
                 version   print the version (also --version)"
            );
            ExitCode::FAILURE
        }
    }
}

/// `ensure`: start the daemon if it isn't already running. Both a CLI word
/// (a `restart`, a manual bring-up) and the bare command's watchdog path.
fn daemon_ensure() -> ExitCode {
    spawn::ensure()
}

/// The bare command: ask the daemon for the line this status line is —
/// the session's own, or the subagent's whose task ccline named. `fields`
/// (Some) narrows the answer to those fields' bare values, single-space
/// joined, undressed — for a status line (ccline) that gives each field
/// its own item, colored and worded its own way. A field that isn't
/// showing is dropped from the join, so an item goes empty rather than
/// wrong.
fn status_line(fields: Option<&str>) -> ExitCode {
    let input = std::io::read_to_string(std::io::stdin()).unwrap_or_default();
    let (session, agent) = match config::request_of(&input) {
        Some(r) => r,
        None => return ExitCode::SUCCESS, // no session id: nothing to say
    };
    // the socket query is the whole cost; a dead daemon is restarted
    // after, so the status line is never held up by the bring-up
    let text = match (fields, agent.is_empty()) {
        (Some(f), true) => ipc::fields_line(&session, f),
        (Some(f), false) => ipc::agent_fields_line(&session, &agent, f),
        (None, true) => ipc::line(&session),
        (None, false) => ipc::agent_line(&session, &agent),
    };
    if let Some(text) = text {
        println!("{text}");
    }
    let _ = daemon_ensure();
    ExitCode::SUCCESS
}
