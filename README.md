# magpie-status

The magpie gateway's routing, live, on the status line — one Rust binary in two shapes:

- **bare** (no args): the status line's foreground command. Claude Code's JSON state arrives on stdin, the daemon is asked over its socket for the session's line, that goes to stdout. One connect, no file, no network: well under a millisecond.
- **`daemon`**: holds one SSE connection to the gateway's `/v1/magpie/route-events`, keeps every session's line in memory, and answers the bare command over a **Unix socket** (an abstract name on Linux, a `$TMPDIR` socket file on macOS — see Platforms). The bare command self-spawns it when it finds it dead — the status line's own once-a-second call is the watchdog.

Nothing is written to disk. State lives in the daemon's memory. The process channel is a Unix socket, and it differs by platform because the kernels do:

|       | endpoint                                                         | single-instance gate |
| ----- | ---------------------------------------------------------------- | -------------------- |
| Linux | abstract name `\0magpie-status-<uid>` — no file, no path         | the abstract `bind` itself (atomic, gone with the process) |
| macOS | a socket file in the user's private `$TMPDIR` (mode 0600), empty | an `flock` on a sibling lock file (gone with the process), then bind |

Either way a `connect` is the liveness probe, and only this uid's processes are answered (`SO_PEERCRED` on Linux, `LOCAL_PEERCRED` on macOS). On macOS a daemon killed with SIGKILL leaves one empty socket file in `$TMPDIR`; the next daemon takes the flock and replaces it, and the OS prunes `$TMPDIR` on its own.

## What the line shows

The line is the gateway's own phase, untranslated, then the details the patched feed carries:

```text
started 󰳿 0 B
attempt: sensenova/glm-5.3 󰳿 0 B
responding: sensenova/glm-5.3 󰳿 12.1 KB ≈ 234 tok 󰉑 1.9s 󰓅 162 tok/s
attempt_done: trae-cn/deepseek 󰳿 21.5 KB ≈ 480 tok · attempt 2 · fallback 󰉑 0.8s 󰓅 152 tok/s 󰎄 2.8s · error: quota used up
done: sensenova/glm-5.3 󰳿 12.1 KB ≈ 234 tok 󰉑 1.9s 󰓅 162 tok/s 󰎄 3.4s
done (compact): sensenova/glm-5.3 󰳿 12.1 KB ≈ 234 tok 󰉑 1.9s 󰓅 162 tok/s 󰎄 3.4s
dropped: sensenova/glm-5.3 󰳿 12.1 KB ≈ 234 tok 󰉑 1.9s 󰓅 162 tok/s 󰎄 3.4s
```

- the byte count is always shown, led by 󰳿; the token estimate joins it once the gateway has learned a rate for that provider/model, as a raw count (`2300 tok`, never `2.3k`);
- `attempt`/`fallback` appear only once a retry has happened;
- 󰉑 is the time to the first content byte, and 󰓅 the generation rate (the estimate over total minus ttft) — only a streamed reply has the numbers, and a reply still streaming shows a running rate (the elapsed time taken from the content's last arrival, since the gateway reports no total until `done`);
- 󰎄 is the request's (or finished try's) wall time; a non-streamed request tells just bytes and total;
- the request's purpose is named in parentheses when the gateway knows one (`compact`, `agent_summary+inferred`, …);
- `error` is the last try's error text, truncated at `error_max_chars` characters (0 keeps all of it);
- a finished request keeps its line (`done`/`dropped`) until the session's next request replaces it;
- a session with no request yet — or whose line the daemon lost when it restarted — reads `placeholder`, a template filled from the gateway **once per new session** (never polled), configured as `[style.placeholder] template`. Its variables are `{1d}`, `{7d}`, `{30d}`, `{60d}` and `{90d}` — the tokens and cost over that many calendar days, from **one** `GET /v1/magpie/usage?period=last:2160h` (90 days back, bucketed by day; `last:` takes hours, and a longer window would bucket by week). Tokens are `input + output + cache_read`, in millions to one decimal or billions to two past a thousand millions; cost to one decimal. Trailing zeros are dropped, so `$236.0` reads `$236` and `36.0M` reads `36M`. The shipped value is `magpie · {1d} / {7d} / {30d} / {60d} / {90d}`, which reads `magpie · 1d 124.9M Tokens $1.6 / 7d 1.12B Tokens $112.9 / …`. A log shorter than the window sums the days it has. A segment between ` · ` whose variable the gateway didn't answer is dropped whole, so an unreachable gateway leaves only the template's literal words; `template = ""` shows nothing, and a template with no variable (`idle`) is shown as written and costs no read;
- only a request that showed a reply or failed is followed at all: a quiet non-streamed success — Claude Code's title-helper calls — never touches the line, so the last real reply's totals stay up. The same rule means a real request's `started`/`attempt` phases appear only once its first content does (the feed cannot tell the two apart before that).

The tool targets this deployment's patched gateway
([cli-tools/magpie](https://github.com/zydou/cli-tools/tree/main/magpie)):
the route-events feed there tells each route's session and the Claude Code subagent it is of, the try's error text, and streams a `route_progress` event with the reply's running bytes / estimated tokens. There is no fallback for an unpatched gateway — it tells no session, so the map stays empty and the status item stays blank. That is the honest answer when the two versions don't match.

## Styling the line

Both the order of the fields and each field's dressing are yours, in `config.toml`. A field left out of `order` never shows:

```toml
[style]
# phase, kind, provider, model, bytes, tok, attempt, fallback, ttft, tps,
# total, error
order = ["provider", "model", "bytes", "tok", "ttft", "tps", "total"]

[style.bytes]
prefix = ""
suffix = ""

[style.tok]
prefix = " ~ "
suffix = " tok"

[style.ttft]
prefix = "  "
suffix = ""
```

`prefix` and `suffix` wrap a field's value whenever the field is shown at all — an estimate still 0, a retry that hasn't happened, or an empty error show neither. The values are bare: every word and unit (`tok`, `tok/s`, `attempt`, `error:`) is part of a prefix or suffix, so a field can read any way you like. Missing keys keep the shipped look — a key given alone keeps its sibling's default (`[style.tok] prefix = " ~ "` alone leaves `suffix = " tok"`). The shipped defaults, as TOML:

```toml
[style]
order = ["phase", "kind", "provider", "model", "bytes", "tok", "attempt", "fallback", "ttft", "tps", "total", "error"]

[style.kind]     # shown only when the gateway names the request's purpose
prefix = " ("
suffix = ")"
[style.provider]
prefix = ": "
[style.model]
prefix = "/"
[style.bytes]
prefix = " 󰳿 "
[style.tok]
prefix = " ≈ "
[style.attempt]
prefix = " · "
[style.fallback]
prefix = " · "
[style.ttft]
prefix = " 󰉑 "
[style.tps]
prefix = " 󰓅 "
[style.total]
prefix = " 󰎄 "
[style.error]
prefix = " · "
```

The style is read with the rest of the config, so a change lands on the daemon's next (re)connect — `magpie-status restart` applies it at once. The render path itself never reads config.toml.

## Fields as their own items

`magpie-status fields <field,field,…>` reads the same line narrowed to those fields: their **bare values**, single-space joined, no dressing — for a status line (ccline) that lays each field out as its own item, colored and worded its own way. The whole dressed line comes from the bare command (no argument) as before; the same stdin, the same daemon, one socket read either way.

```sh
magpie-status fields phase,provider,model   # responding sensenova glm-4.7
magpie-status fields placeholder            # magpie · 1d 188M Tokens $2.4 / 7d …
```

- a field that isn't showing (an estimate still 0, no retry, no error) is dropped from the join, not zeroed — an item goes empty rather than wrong;
- `placeholder` in the list is the session's greeting: with no request yet it is the whole answer (the same template the bare command would head the line with), and once the session has a line it reads as nothing;
- an unknown name is dropped; every field the line has is available — `phase, kind, provider, model, bytes, tok, attempt, fallback, ttft, tps, total, error, placeholder`, and the feed's wider ones: `account` (the account or key that answered, the usage ledger's word for it — `seventh7266`), `seatUser` (a provider seat's real sign-in, where its account name is only a label), `wire` (the model id it went out under, when another than the asked one), `upstream` (the provider an aggregator said answered behind it), `effort` and `tier` (the reasoning level and service tier it went at), `restWhy`/`restUntil` (why the try before this one failed and rests, when the next is the story of a fallback), `inTok`/`outTok`/`cacheRead`/`cacheWrite` (the counted tokens of the try that answered, once done — `tok` is the running estimate until then), `group` (the routing group's name), `rule` (the rule that decided it), and `client` (the client that asked);

A selection may instead be a **template** — `{provider}/{model}` — with each `{field}` the field's bare value and every other character as written:

```sh
magpie-status fields '{provider}/{model}'           # sensenova/glm-4.7
magpie-status fields '{phase}: {provider}/{model}'  # responding: sensenova/glm-4.7
```

- a field that isn't showing makes its variable empty — the words around it stay, so `{provider}/{model}` with no model reads `sensenova/`;
- an unknown name stays written (`{nope}` visibly wrong), and `{placeholder}` is the greeting — answered whole when the session has no line, empty once it has one;
- an unterminated `{` is literal to the end.

A ccline config gives each item its own color by pointing several `cmd` metrics at the one command, each with its own `fields` argument (their cache entries are keyed by the whole command, so they never share); `icon` and the item's wording replace the prefix/suffix the dressed line would carry. Give each `cache_s = 0` to keep the reading live.

## Subagent lines

Claude Code draws a line under each running background agent (`subagentStatusLine`), and the one command serves those too. The daemon keeps one line per subagent beside the session's own: a subagent's line follows only that subagent's requests, never its lead's, and the session's line follows only the conversation's own turns. ccline hands each task's line its own task alone on stdin and keeps its output under that task's cache entry, so several running subagents never show each other's reading. Give the subagent `cmd` `cache_s = 0` (the ccline default is 10 s) to keep it live.

A subagent line takes its own style, `[subagent]`, with the same `order` / prefix / suffix shape as `[style]` — a field left out never shows:

```toml
[subagent]
order = ["phase", "bytes", "tok", "tps", "error"]

[subagent.bytes]
prefix = " 󰳿 "
[subagent.tok]
prefix = " ≈ "
```

That is also the shipped subagent look: fewer fields than the session's line, since the task row already tells the model and its elapsed time. There is no placeholder on a subagent line — before its first request it shows nothing and Claude Code keeps its own row text; a finished request stays until the subagent's next one.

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

ccline's config (`~/.claude/ccline/config.toml`) keeps the `cmd` metric as it was — the bare command reads stdin and prints the line, like the bash script before it. The same command is the `subagent` line's `cmd`; with `subagentStatusLine` pointed at ccline, each running subagent gets its own line. A line stays after its request ends; a dead daemon is told by the failed socket connect, so a dead one leaves a blank item and a live one keeps the last state.

A line lives only in the daemon's memory, so a daemon restart (an upgrade, a crash, a reboot) loses every session's `done`/`dropped` line at once: each window reads `placeholder` until that session sends its next request. The snapshot that a reconnect takes names only the requests going at that moment, so it cannot bring a finished line back — that is by design, and no line is written to disk to survive the restart.

## Platforms

Linux x86_64/aarch64 (musl primary, gnu fallback) and macOS 13+ (arm64 and x86_64). Builds for every target:

```sh
cargo build --release                                        # host
cargo zigbuild --release --locked --target x86_64-unknown-linux-musl
MACOSX_DEPLOYMENT_TARGET=13.0 cargo zigbuild --release --locked --target aarch64-apple-darwin
MACOSX_DEPLOYMENT_TARGET=13.0 cargo zigbuild --release --locked --target x86_64-apple-darwin
```

`.github/workflows/release.yml` builds, tests and publishes all of them per target.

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

One daemon, one loop plus one socket thread: snapshot (cursor + the going routes) → open the SSE stream → each event updates the session map in memory → on end, back off and reconnect; a 409 (the gateway restarted, the epoch changed) means: snapshot again. Config is re-read every cycle — a rotated key never needs a restart. The socket thread answers `S <session>` (the line), `P` (the pid), `L` (the log ring) and `Q` (exit), only to this uid's processes. No signal handler: SIGTERM kills the process, the kernel frees the socket name, a restart re-attaches from a fresh snapshot (progress is never replayed by design). The only voluntary exit is a config that fails to load: a typo'd key is an operator error to surface loudly.
