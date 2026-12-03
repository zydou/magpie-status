# magpie-status

The magpie gateway's routing, live, on the status line — one Rust binary in two shapes:

- **bare** (no args): the status line's foreground command. Claude Code's JSON state arrives on stdin, the session's line goes to stdout. A few file reads, no process, no network: ~1 ms.
- **`daemon`**: holds one SSE connection to the gateway's `/v1/magpie/route-events` and writes every session's line to a shared cache. The bare command self-spawns it when it finds it dead — the status line's own once-a-second call is the watchdog.

## What the line shows

```text
route                              no try out at a vendor yet
holding: sensenova/glm-5.3          at a vendor, nothing back yet
streaming: sensenova/glm-5.3 · 2.3k      content is coming
retry: trae-cn/deepseek-v4          last try failed, the next is out
```

The tool targets this deployment's patched gateway
([cli-tools/magpie](https://github.com/zydou/cli-tools/tree/main/magpie)):
the route-events feed there tells each route's session and streams a `route_progress` event with the reply's running bytes / estimated tokens, and the token count comes from that event. There is no fallback for an unpatched gateway — it tells no session, so the cache stays empty and the status item stays blank. That is the honest answer when the two versions don't match.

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

ccline's config (`~/.claude/ccline/config.toml`) keeps the `cmd` metric as it was — the bare command reads stdin and prints the line, like the bash script before it. The staleness window: a cache line older than the config's `stale_after_s` (20 s default) is hidden, so a dead daemon leaves a blank item, never a stale one.

## Commands

```sh
cargo test && cargo clippy --all-targets && cargo build --release
```

```text
(none)    the status line's read: session's state from the shared cache
daemon    run the SSE feed in the foreground (dev)
ensure    start the daemon if it isn't running (the watchdog's path)
stop      stop the running daemon (the flock is the verdict)
restart   stop it and start a fresh one
status    report whether the daemon is running
version   print the version
```

## Debugging

The daemon's log is JSONL on stderr, appended to `<state>/log.jsonl` (`/run/user/<uid>/magpie-status/`, or `/tmp/magpie-status-<uid>/` without it). `daemon` in the foreground prints the same lines to the terminal. The state dir holds `sessions.tsv` (the shared cache: a millisecond stamp, then one `session<TAB>text` line per active session), `stale` (the staleness window) and `daemon.lock` (the flock; held while the daemon lives).

## Architecture

One daemon, one thread, one loop: snapshot (cursor + the going routes) → open the SSE stream → each event updates the session map and rewrites the cache (temp-and-rename) → on end, back off and reconnect; a 409 (the gateway restarted, the epoch changed) means: snapshot again. Config is re-read every cycle — a rotated key never needs a restart. No signal handler: SIGTERM kills the process, the kernel releases the flock, a restart re-attaches from a fresh snapshot (progress is never replayed by design). The only voluntary exit is a config that fails to load: a typo'd key is an operator error to surface loudly.
