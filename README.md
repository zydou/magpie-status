# magpie-status

The magpie gateway's routing, live, on the status line — one Rust binary in two shapes:

- **bare** (no args): the status line's foreground command. Claude Code's JSON state arrives on stdin, the daemon is asked over its socket for the session's line, that goes to stdout. One connect, no file, no network: well under a millisecond.
- **`daemon`**: holds one SSE connection to the gateway's `/v1/magpie/route-events`, keeps every session's line in memory, and answers the bare command over an **abstract Unix socket** (a name in the kernel's namespace: no file, no directory, gone with the process). The bare command self-spawns it when it finds it dead — the status line's own once-a-second call is the watchdog.

Nothing is written to disk. There is no cache file, no lock file, no log file: state lives in the daemon's memory, and the socket name is the single-instance lock and the liveness probe in one.

## What the line shows

```text
route                              no try out at a vendor yet
holding: sensenova/glm-5.3          at a vendor, nothing back yet
streaming: sensenova/glm-5.3 · 2.3k      content is coming
retry: trae-cn/deepseek-v4          last try failed, the next is out
```

The tool targets this deployment's patched gateway
([cli-tools/magpie](https://github.com/zydou/cli-tools/tree/main/magpie)):
the route-events feed there tells each route's session and streams a `route_progress` event with the reply's running bytes / estimated tokens, and the token count comes from that event. There is no fallback for an unpatched gateway — it tells no session, so the map stays empty and the status item stays blank. That is the honest answer when the two versions don't match.

## Setup

```sh
cargo build --release
cp target/release/magpie-status ~/bin/

mkdir -p ~/.config/magpie-status
# config.toml: base_url = the gateway, key = a read-only gateway key
cp config.example.toml ~/.config/magpie-status/config.toml
$EDITOR ~/.config/magpie-status/config.toml

magpie-status ensure    # start the daemon
```

ccline's config (`~/.claude/ccline/config.toml`) keeps the `cmd` metric as it was — the bare command reads stdin and prints the line, like the bash script before it. The staleness window: the daemon hides every line once it has heard nothing (heartbeat included) for `stale_after_s` (20 s default), so an unreachable gateway leaves a blank item, never a stale one.

## Commands

```sh
cargo test && cargo clippy --all-targets && cargo build --release
```

```text
(none)    the status line's read: the session's line, from the daemon
daemon    run the SSE feed in the foreground (dev)
ensure    start the daemon if it isn't running (the watchdog's path)
stop      stop the running daemon (the socket name going is the verdict)
restart   stop it and start a fresh one
status    report whether the daemon is running, and its recent log
version   print the version
```

## Debugging

The daemon logs JSONL to stderr and keeps the last 200 lines in memory. `daemon` in the foreground prints them to the terminal; `status` asks a running daemon for its ring and prints it. There is no log file to find or rotate. `status` also names the pid, read from the daemon over the same socket — a connect is the liveness probe, since the socket name exists only while its process does.

## Architecture

One daemon, one loop plus one socket thread: snapshot (cursor + the going routes) → open the SSE stream → each event updates the session map in memory → on end, back off and reconnect; a 409 (the gateway restarted, the epoch changed) means: snapshot again. Config is re-read every cycle — a rotated key never needs a restart. The socket thread answers `S <session>` (the line), `P` (the pid), `L` (the log ring) and `Q` (exit), only to this uid's processes (SO_PEERCRED). No signal handler: SIGTERM kills the process, the kernel frees the socket name, a restart re-attaches from a fresh snapshot (progress is never replayed by design). The only voluntary exit is a config that fails to load: a typo'd key is an operator error to surface loudly.
