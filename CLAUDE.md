# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

`magpie-status` is a status-line tool for the user's self-hosted magpie gateway. One Rust binary, two shapes:

- **bare** (no args / `fields <selection>`): the foreground command. Claude Code's status JSON arrives on stdin, the daemon is asked over a Unix socket, the line goes to stdout. Must stay fast — ccline calls it every second (measured ~2 ms median).
- **`daemon`**: holds one SSE connection to the gateway's `/v1/magpie/route-events`, keeps every session's line in memory, answers the bare command over an abstract Unix socket (Linux) or `$TMPDIR` socket file (macOS). The bare command self-spawns the daemon when dead — the status line's once-a-second call is the watchdog.

**Zero disk writes, ever.** State is memory only; the Linux socket is an abstract kernel name; logs are a 200-line in-memory ring read via `magpie-status status`. Never add a file, cache, or persistence layer.

The tool targets a **patched gateway** (`cli-tools/magpie/route-events-verbose.patch` upstream of this repo): the patch adds session/sub identity, progress, and the wide fields to the route-events feed. There is deliberately no fallback for an unpatched gateway. Changing what the line can show usually means changing the gateway patch first, then `Route`/`Field` here.

## Commands

```sh
cargo test                       # all tests (fast, <1 s; 45 of them)
cargo test render                # one module's tests
cargo test a_done_event_reads    # one test by name substring
cargo clippy --all-targets       # CI gate; RUSTFLAGS=-D warnings
cargo build --release            # host build
magpie-status status             # running daemon? pid + last log lines
magpie-status restart            # apply config changes at once
magpie-status stop
```

CI (`.github/workflows/release.yml`) runs fmt+clippy+audit once, then builds 6 targets with `cargo zigbuild` (musl primary, gnu fallback, darwin arm64/x86_64; `MACOSX_DEPLOYMENT_TARGET=13.0`). Release flow: bump `Cargo.toml` version, **then `cargo update -w`** (a tag build uses `--locked`; a stale Cargo.lock fails CI), commit `chore: release vX.Y.Z`, push tag `vX.Y.Z`. After release: install via mise, update the chezmoi pin (`exact_mise/config.toml.tmpl`), `chezmoi apply --force`, restart the daemon.

## Architecture

Data flows one way: gateway SSE events → `feed.rs` (track) → `State.sessions` → `ipc.rs` (render on ask) → bare command's stdout. Modules:

- `main.rs` — arg dispatch. `fields` joins **all** args after the word `fields` with spaces, so a quoted template keeps its own spaces. Bare command also calls `spawn::ensure` after answering (watchdog, never before answering).
- `render.rs` — `Route` (the event's `route` JSON, serde-renamed: `providerKeyName` → `provider_key_name` etc.), `Field` enum (one variant per selectable field), `value()` (a field's bare value, `None` when the route doesn't show it), `line()` (dressed line per `Style`), `fmt_bytes` (B plain, KB 1 decimal, MB 2, trailing zeros trimmed), `fmt_secs`. The `Field` enum and `ipc::parse_field` must move together.
- `ipc.rs` — Unix socket both ways. Server thread answers one line per connection: `S <session> [F <fields>]`, `A <session> <agent> [F <fields>]` (A splits at the **last** ` F ` so templates keep their spaces), `P` pid, `L` log ring, `Q` exit. Only this uid's processes are answered (`SO_PEERCRED`/`LOCAL_PEERCRED`). `line_for` is the heart: route → template (`render_template`) or bare-name join (`join_fields`) or dressed line; no route → placeholder, only when the selection names it. The usage-read tail (`FIRST_WAIT` 4 s; bare command's socket timeout is 6 s; ccline's `timeout_ms` must be ≥ 6000) fills `{1d}`…`{90d}`/`{placeholder}` — the read is deduped by `read`/`reading` guards, once per session, never polled.
- `feed.rs` — daemon loop: snapshot seeds `sessions`, stream moves it event by event, on end back off and reconnect; 409 (epoch changed) → snapshot again. `track` only lets a route write a line once it `worth_showing()` (a ttft, a token estimate, or a failure) — quiet helper calls (Claude Code's title generation) never touch the line. Sessions map is `session → subagent → Session` (subagent `""` is the conversation's own).
- `status.rs` — the placeholder's usage read: one `GET /v1/magpie/usage?period=last:2160h` (90 days bucketed by day), `{1d}`…`{90d}` variables, segments between ` · ` whose variable the gateway didn't answer are dropped whole.
- `config.rs` — `request_of` also parses the stdin JSON: session id, and the subagent's task id when `tasks` has exactly one. Config is re-read every daemon cycle; the render path never reads config.toml (user requirement — 1 s reads must not touch disk).
- `sse.rs` — thin ureq wrappers. Stream agent sets only connect/response timeouts, never a body/global timeout (heartbeats are 15 s apart and would be killed).

`fields` selection semantics (in `ipc.rs`): plain comma list → values dressed by `[style.<field>]` prefix/suffix (subagent selections take `[subagent]`), concatenated with nothing between them — a separator is the user's to write in a prefix/suffix, never the join's; not-showing fields dropped from the join; template (a clause containing `{`…`}`) → each `{field}` its bare value, everything else literal, not-showing → empty variable, unknown name stays written, `{placeholder}`/`{1d}`…`{90d}` filled from the usage read.

## Conventions

- Comments and doc comments are English, deliberate, and explain *why* (the repo's style is dense reasoning in `///` docs — keep it when editing nearby).
- User-facing docs: README.md is written in **Chinese**.
- `Style` is deserialized by hand, key by key (never `#[serde(default)]` on a `Part` — a half-written table must keep the sibling default, serde would zero it).
- Commits: Conventional Commits, `Co-Authored-By: Claude Code <noreply@anthropic.com>` trailer, `docs:` subjects need `[skip ci]`. Global pre-commit hooks run rustfmt/taplo in fix mode — if a hook rewrites a staged file the commit fails; review the diff and re-stage.
- The shipped placeholder template and field list appear in README.md, config.example.toml, `main.rs` usage text, and `parse_field` — update all of them together when adding a field.
