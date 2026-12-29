# Cross-CLI Session Orchestrator (`ccm session`)

## Problem

Running multi-provider workflows across Claude Code, Antigravity (`agy`), and Codex requires a single CLI surface that any agent or human can use to start sessions on any provider, sleep at zero tokens until actionable state changes occur, inspect live progress, answer blocking or asynchronous prompts, redirect or interrupt work, and release hosts cleanly—independently installable without the Rune desktop app.

## Non-goals (v1)

- Rune UI views, Swarm Board cards, or socket client wiring inside `ccm-app` (deferred to v2; the daemon protocol and session safety lock keep that path clean).
- Model-roster roles, presets, skills, or per-CLI MCP server injection.
- Built-in Git worktree creation or cleanup (callers pass `--cwd`).
- `--permissions` CLI flag (CLIs load their native configs and CCM's `config.json` `sessions` settings).
- `--oneshot`, concurrency/disk/slot caps, same-`cwd` warnings, or macOS desktop notifications.

## Packaging, Boundaries & Mechanical Gates

- The orchestration runtime lives in a Rune-free root workspace crate (`crates/orch`) linked by `crates/cli` (`ccm`), depending on `client/crates/ccm-core` and `client/crates/ccm-domain` by path.
- `cargo install --path crates/cli` resolves only the root workspace lockfile: zero Rune or GPU crates are fetched and `client/rust-toolchain.toml` is not required.
- `crates/orch` separates pure logic from I/O: `machine/` holds the pure state machine (zero `std::fs`, `std::net`, `std::process`, or wall clock; driven solely by typed inputs and an injected `Clock`), while `protocol.rs`, `lock.rs`, `journal.rs`, `daemon/`, and `client.rs` stay thin cohesive modules (≤400 prod LOC target; ≤600 enforced by `scripts/tests/file_size_test.sh`).
- `crates/orch` reuses `ccm-core`'s three live drivers (`ClaudeDriver`, `AgyDriver`, `CodexDriver`), `ChildGroup` watchdogs, `Queue`, `RequestLock`, and `Hosts` (over `HostStores` with a single non-closing pseudo-window, or a window-free host slice extracted inside `ccm-core`) so wire protocols and mid-turn queue policy exist in one place.
- Mechanical enforcement (checked by `make test` / `make lint`): `clippy::unwrap_used`/`expect_used` denied through the root `[workspace.lints.clippy]`, which `crates/orch` inherits; `checks.toml` extends `rust-sleeps` and `rust-todo` to `crates/orch/**/*.rs` plus a socket-path rule restricting default runtime-dir resolution to one `OrchConfig::from_env()` helper (matching `cache-dir`) so tests never touch the user's live daemon; `client/scripts/check-structure.sh` allows only this root → `client/crates/ccm-core` edge; `make test` asserts `cargo tree -p claude-code-manager-cli` has zero `rune` packages (`awk '$1 ~ /^rune/'`).

## Daemon Ownership, Safety Lock & Version Skew

- **Auto-started Unix-socket daemon (`ccm _daemon`):** Hidden mode of the `ccm` binary (`tmux`-style). Idle state uses zero background processes; the first mutating command spawns the daemon on a per-user Unix socket (overridable via env for isolated tests). It exits automatically after 60s with zero live hosts.
- **Turn-scoped hosting:** Native provider session files (`~/.claude`, `~/.gemini/antigravity-cli`, `~/.codex`) are the source of truth. A host remains alive only while its session is `Running`, `AwaitingInput`, or holds active `BackgroundWork`; idle hosts are reaped after a 30m TTL and transparently resumed by session ID on the next `send`.
- **Clean environment & sandbox behavior:** The daemon detaches from its caller and builds a clean child environment via `real/programs.rs` (`LoginEnv` and `scrubbed`) so a caller's CLI markers (e.g., Claude Code session env vars) never leak into workers. If an OS sandbox denies connecting to the socket, the client fails fast with a one-line explanation instead of spawning a crippled daemon.
- **Per-session safety lock:** A lightweight per-session lockfile checked by both the daemon and `ccm-app`'s `Hosts::start` prevents two live CLI processes from attaching to the same session ID simultaneously. Closing a warm host (`ccm session close` or closing the host in `ccm-app`) releases the lock for clean two-way handoff; in v2, `ccm-app` connects to the daemon socket as a second client.
- **Disk journal & build-id skew:** The daemon maintains an append-only per-session journal and a live-hosting index on disk so read-only queries (`ls`, post-mortems) work when the daemon is stopped. At startup it prunes inactive journals older than the configured retention period (seven days by default). Hosted sessions, turns and questions awaiting interruption, retained ancestors and rekey aliases survive. Background work without a host expires on the same schedule as a finished turn. Expired forwarding stubs can be removed only after their target is gone. Client and daemon exchange build IDs over additive line-JSON: an idle outdated daemon replaces itself immediately; a busy daemon finishes active turns first.

## CLI Surface (`ccm session`)

Eight live subcommands join the existing read-only `ccm session` verbs, plus `--tail [N]` on `ccm session read`. Every live verb accepts `--json` for schema-tested machine-readable output alongside concise human text:

| Verb | Behavior |
|---|---|
| `spawn` | Start a new session (`--provider`, `--model`, `--effort`, `--cwd`, prompt via arg / `--file` / stdin `-`). Waits for the CLI startup handshake (~1–2s), then prints the native session ID. A nonempty `Info.models` list lets `spawn` check the model (listed or resolved ID) and effort before returning the ID. Claude can include the requested ID as a custom model even if the first turn will fail. Propagates parent session ID via `DriverSpec.env` for run-tree visibility. |
| `send <id> [prompt \| --file \| -] [--now] [--model ...] [--effort ...]` | Send a prompt to `<id>`. If warm, writes directly to the live host; if cold on disk (idle-reaped or closed from `ccm-app`), resolves provider + `cwd` via `crates/core`, checks the safety lock, and resumes transparently. Mid-turn: plain `send` matches `ccm-app` defaults (queues on Claude/Codex, steers on Agy); `--now` sends it as Interrupt on Claude (the turn stops, the prompt runs next) and as Steer on Codex and Agy, and prints which action occurred. |
| `wait <id...> [--all] [--idle] [--timeout <dur>] [--quiet <dur>]` | Level-triggered zero-token sleep on the daemon socket. Returns immediately if any listed session is already in an actionable state; safe to re-issue after caller timeouts. Default wakes on first actionable session; `--all` waits for all listed sessions while still breaking immediately on questions, async notes, failures, or quiet warnings. Wakes when a turn ends even if background commands remain running (reporting those commands and keeping the host alive); `--idle` waits until both turn and background work finish. Reports the state and wake reason without reply text. The `read` command uses `ccm session read <id> --from <turn>` pinned to the saved prompt and `--tail` if the prompt cannot be located. Exit codes: `0` turn done, `2` awaiting input / async note, `3` failed / host died, `124` quiet / timeout. |
| `answer <id> <req_id> ...` | Answer a blocking `RequestCard` (option index/label, free text, JSON answers, dismiss, or permission allow/deny; `--stdin` for secret fields). `req_id` rejects stale replies. Callers have full authority to answer/approve; escalation policy belongs to skills. |
| `stop <id>` | Interrupt the running turn or, between turns, end each background task the CLI can stop and the turn that this wakes, while keeping the session resumable; escalates to host termination after a grace period if the CLI ignores it. |
| `close <id... \| --all>` | Terminate warm host process(es) immediately, freeing RAM and releasing the per-session safety lock. Never deletes session files. |
| `ls [--live] [--limit N]` | Filter to warm hosts with `--live` (empty offline). Sort by state with `AwaitingInput` first, longest in state first, then ID. Take the first N matches if limited. Show the parent-child tree, state, provider/model/effort, elapsed, current step, background commands, process-group RSS, `cwd`, branch for warm hosts, and session ID. Report total worker memory, free disk and the number omitted when truncated. Offline uses the same ordering and limits. |
| `watch [id...]` | Streaming scrolling terminal log of tool/step activity and assistant updates (`--tools-only`, `--json`; omits IDs to follow all managed sessions). No TUI. Never starts a daemon: with none running it refuses (exit `1`), distinct from a watch whose daemon stops mid-stream. |
| `read <id> --tail [N]` | Bare `--tail` prints only the assistant prose after the last user prompt. A positive N selects the last N turns with normal formatting and output options. With no separate positional id, the value after `--tail` names the session, even for a numeric prefix. Neither form accepts `--from` or `--to`. |

## State Machine & Invariants

```mermaid
stateDiagram-v2
    [*] --> Cold
    Cold --> Starting: spawn / send (cold)
    Starting --> Running: handshake ok
    Starting --> Cold: startup error
    Running --> Idle: turn ok or stop (no bg work)
    Running --> BackgroundWork: turn settles with background work
    Running --> AwaitingInput: blocking RequestCard
    Running --> Failed: turn error without background work / host crash
    Idle --> AwaitingInput: detached request
    Failed --> AwaitingInput: detached request
    BackgroundWork --> AwaitingInput: detached request
    AwaitingInput --> AwaitingInput: turn ends with detached cards open
    AwaitingInput --> Running: last card closes during turn
    AwaitingInput --> BackgroundWork: last card closes with background work
    AwaitingInput --> Idle: last card closes after successful turn
    AwaitingInput --> Failed: last card closes after failed turn / crash
    AwaitingInput --> Cold: close / stop-kill
    BackgroundWork --> Running: bg done (auto-turn) / send
    BackgroundWork --> Idle: bg done after successful turn
    BackgroundWork --> Failed: bg done after failed turn
    BackgroundWork --> Cold: close
    Idle --> BackgroundWork: background work reported
    Idle --> Running: send
    Idle --> Cold: close / idle TTL (30m)
    Failed --> BackgroundWork: warm host reports background work
    Failed --> Running: send (warm)
    Failed --> Starting: send (after crash)
    Failed --> Cold: close / idle TTL
```

- **Level-triggered `wait`** reports open cards first. An Agy request received with no prompt in flight belongs to detached work and keeps its request ID across later turns. A new `send` starts tracking the next turn immediately, even while the session stays in `AwaitingInput`. Once the last card closes, `wait` follows the latest turn or reports its settled outcome.
- **Quiet timer (default `5m` wire silence):** Tracks time since last meaningful driver event while `Running`. Fires at most once per quiet interval (recording the last alerted marker so re-issuing `wait` never busy-loops), reporting elapsed silence and any open tool call. Never auto-kills or auto-continues.
- **Codex asynchronous notes (`delivery: "async"`):** Parsed in `codex/translate` from `codex app-server` agent messages (`delivery: "async"` + optional `questions`) as a dedicated non-blocking `ChatEvent` rather than entering `RequestLock`. Wakes `wait` once with exit code `2` while keeping state `Running` (caller responds via `send --now` or ignores), logs to the journal, and repeats in the turn's final report.
- **Background work** keeps a warm host in `BackgroundWork` between turns when no card is open, even if the host reports the work after the turn ends. Plain `wait` reports a failure immediately. Once the work finishes or stops, the session returns to `Idle` or `Failed`, `wait --idle` reports the turn outcome and the idle TTL starts.
- **Single-writer lock:** At most one live host (daemon or `ccm-app`) holds a given session ID at any instant; lock acquisition is atomic and stale locks from dead PIDs are reclaimed safely.
- **Crash honesty:** `ChildGroup` kernel-pipe watchdogs terminate worker process groups if the daemon dies. On restart, any journaled `Running` turn is marked `Interrupted` and never automatically replayed.

## Verification (4-Layer Pyramid)

- **L1 Pure domain (`< 1s`):** `crates/orch` `machine/` unit + `proptest` invariants on a virtual `Clock` covering level-triggered waits, quiet-timer single-fire cadence, `BackgroundWork` retention and `--idle` barriers, session rekey forwarding, build-id version skew, and atomic lock reclamation.
- **L2 Consolidated offline integration (`tests/offline/main.rs`, single parallel binary):** Real Unix sockets + real daemon + scripted `DriverFactory` + virtual `Clock` + `TempDir` runtime dir (zero wall-clock sleeps), covering all 8 verbs, `send --now` across all 3 provider semantics, Codex `delivery: "async"` wake + steer, background-command wake vs `--idle`, `answer` with valid and stale `req_id`, `ccm-app` ↔ daemon safety-lock refusal, `scrubbed` env isolation, and `ChildGroup` SIGKILL orphan cleanup.
- **L3 Real-binary CLI walk & packaging gate:** Spawns the compiled `ccm` binary end-to-end (testing real arg parsing, stdin/`--file` prompts, `--json` contracts, and exit codes `0`/`2`/`3`/`124`), verifies zero `rune` packages in `cargo tree` and clean-`CARGO_HOME` resolution, and passes `make test` (`scripts/check`, `clippy`, `file_size_test.sh`, `spec_hygiene_test.sh`, `check-structure.sh`).
- **L4 Live 3-CLI smoke (`make test-live`):** Sandboxed real runs against installed `claude`, `agy`, and `codex` covering `spawn` → `wait` → follow-up `send` → background command wake → `stop` → `close` + `Hosts` lock contention, gated via `Makefile`'s `ran` assertion so renamed or unrun tests fail loud.
