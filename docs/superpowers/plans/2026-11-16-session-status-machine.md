# Session Status Machine Implementation Plan

> **For agentic workers:** Steps use checkbox (`- [ ]`) syntax for tracking. One verified step per commit.

**Goal:** One explicit state machine in `crates/core` decides every session's status; every consumer, backend and frontend, reads its verdict; property tests hold the invariants the past fixes each restored.

**Architecture:** `session::status` holds the input types, the per-region steps, `step` and `verdict`. Core's tail probe and full parse fold file lines through it. The app's poller assembles a `SessionState` per session from the regions it already keeps (hook map, PTY registers, scan, discovery snapshot, merged view times), stores each row's `Verdict`, and broadcasts. The frontend reads `indicator` and `seen_at`.

**Tech Stack:** Rust (core, Tauri app), `proptest` 1 (dev), TypeScript/React, vitest.

**Spec:** `docs/superpowers/specs/2026-11-16-session-status-machine-design.md`

## Global Constraints

- Behaviour stays the same except the bugs the spec lists under "Behaviour changes", each in its own commit with a `CHANGELOG.md` line under **Unreleased** when users can see it. No `FEATURES.md` entry: this is a refactor.
- `session-status.json` keeps its schema, inclusion rules and state rules.
- Code comments: 1–2 lines, the non-obvious why, current state only.
- Worktree `.claude/worktrees/session-status-machine`, branch `feat/session-status-machine`; never merge or push.

## Review Focus

- Every `status_file.rs` test keeps its assertions; only fixtures change to the new row shape.
- A session with no activity row is idle in the frontend: the poller must mint a row for every non-idle session, including unread ones not touched in 60 s (`a_quiet_session_can_be_marked_read`).
- `set_last_viewed` recomputes verdicts at once, or the sidebar flashes unread on a session just read.
- The spec's statechart arrows each have a row in `the_statechart_arrows`.

---

### Task 1: The machine in core

**Files:** create `crates/core/src/session/status.rs`, `crates/core/tests/session_status.rs`; modify `crates/core/src/session/mod.rs`, `crates/core/Cargo.toml`.

- [ ] `Line`, `Line::of`, `HookSignal::of`, `ReportState`, `Input`, `FileTurn`, `Hook::step`, `Report::step`, `Terminal`, `SessionState`, `step`, `Status`, `Indicator`, `Verdict`, `verdict`, `RUNNING_STALE_SECS`, `BUSY_QUIET_SECS`, reproducing `status_file::desired_state` exactly.
- [ ] Regression tests, one per fix in the spec's table, from each commit's real lines and numbers; the TS `deriveStatus` cases ported.
- [ ] `the_statechart_arrows`: one row per arrow of the spec's "What a session shows" diagram that holds before the fixes.
- [ ] Properties: `exactly_one_status`, `never_opened_is_never_unread`, `marking_read_always_works`, `a_turn_ending_line_ends_the_turn`, `an_esc_ends_the_turn`, `a_hosted_turn_runs_however_long_its_tools_take`, `running_needs_a_sign_of_life`, `sources_interleave_freely`.
- [ ] `cargo test -p claude-code-manager-core` → pass. Commit.

### Task 2: Core's file fold goes through the machine

**Files:** `session/event.rs`, `session/parse.rs`, `session/summary.rs`, `tests/session_status.rs`.

- [ ] `Event::awaits_user` = `Line::of(..).is_some_and(Line::hands_turn_to_user)`; `is_activity_turn` = `Line::of(..).is_some()`. Existing event tests pass unchanged.
- [ ] `last_activity` and `summarize` fold through `FileTurn::step`.
- [ ] Property `the_tail_probe_and_the_full_parse_agree` over random JSONL files (every line shape the corpus has, with and without timestamps). Expect it to fail on a timestamp-less turn line: commit the refactor without that shape, then fix in Task 3.
- [ ] Commit.

### Task 3: Fix — a turn line needs a timestamp

- [ ] `Line::of` returns `None` for a user/assistant line without a timestamp; enable the timestamp-less shape in the property. Commit (no CHANGELOG: no such line in the corpus).

### Task 4: Fix — the sidebar follows the published rules

**Files:** `frontend/src/lib/sessionStatus.ts`, `.test.ts`, `components/Sidebar.tsx`.

- [ ] vitest cases for the three divergences in the spec; make `deriveStatus` match `desired_state` (never opened → never unread; the interrupt override before the report; the generic unread rule). Commit with a CHANGELOG line.

### Task 5: Every consumer reads the machine's verdict (backend and frontend, one commit: the payload changes shape)

**Files:** `crates/app/src/{activity,commands,shared,lib,hooks,program_status,terminal,status_file}.rs`.

- [ ] `SessionActivity`: `id`, `last_event_at`, `hosted`, `owner`, `pending`, `#[serde(skip)] state: SessionState`, `status: Verdict`.
- [ ] `hooks::fold_into` steps `Option<Hook>` per session through `Hook::step` and `HookSignal::of`; `program_status::apply` through `Report::step`; `terminal.rs` takes `BUSY_QUIET_SECS` from core.
- [ ] `activity::stamp_hosted` builds each row's state; `activity::derive` sets `viewed` and the verdict on each row and mints rows for other non-idle sessions.
- [ ] `Shared` keeps base and derived rows; `set_last_viewed` recomputes and emits `activity-updated`.
- [ ] `status_file::desired_state` maps verdicts; all its tests keep their assertions.
- [ ] `cargo test` → pass.

**Frontend files:** `useActivity.ts`, `sessionStatus.ts`, `closeGuard.ts`, `openSessions.ts`, `Sidebar.tsx`, `App.tsx`, tests.

- [ ] `LiveActivity` = `{ at, hosted, owner, pending, indicator, seenAt }`; delete `deriveStatus`, `statusInputs` and the input types; keep `showsUnread`.
- [ ] Sidebar, Open tab, close guard and the seen effect read `indicator` / `seenAt`.
- [ ] vitest + `tsc --noEmit` → pass. Commit.

### Task 6: Fix — a terminal that exits stops "running"

- [ ] Property `an_exited_terminal_is_not_running` and the statechart rows for `Exited` (fail first).
- [ ] `SessionState.exited_at`; not-hosted evidence must be newer. `TerminalState` records exit times on every teardown and clears them on spawn; the poller stamps and mints rows for recent exits.
- [ ] Tests pass; CHANGELOG line. Commit.

### Task 7: Fix — a second permission card is the user's turn

- [ ] Property `a_card_the_hooks_report_is_the_users_turn` (fails first).
- [ ] `Hook.last`; in force while `last >= at`; a wait dates from `max(since, at)`; running decays from `max(last, at)`.
- [ ] Tests pass; CHANGELOG line. Commit.

### Task 8: Verify

- [ ] `make test`, frontend tests, `tsc`, `cargo clippy --workspace --all-targets -- -D warnings`.
- [ ] Agent copy on a sandbox `CLAUDE_CONFIG_DIR`: running, unread, card from hooks, view clears; screenshots; `scripts/ui logs`.
- [ ] Re-read the spec against the code; stop the agent copy.
