# Session status as one state machine

*   **Author:** zillydev
*   **Status:** Proposed
*   **Date:** 2026-11-16

--------------------------------------------------------------------------------

## Overview

Every session in the sidebar carries a status dot: green and pulsing while Claude is working, accent-coloured when it is the user's turn and they haven't seen it yet, none otherwise. The Open tab, the close guard and `session-status.json` use the same three states: `running`, `unread`, `idle`.

That status is decided by one piece of logic that has been patched case by case at least nine times. This design replaces the patches with one explicit state machine in `crates/core`, `session::status`: an enum-typed state, one `step(state, &input) -> state`, and one `verdict(&state, now)` that every consumer reads, backend and frontend alike. Property tests feed it random input sequences and check the invariants the patches were each restoring.

Terms:

*   **Input:** one signal about one session: a line of its session file, a relayed hook event, a report Claude prints into ccm's terminal, something ccm's terminal saw, or the user viewing it.
*   **Region:** the part of the state one source owns. Regions never read each other while stepping.
*   **Verdict:** the state read out at a moment: a `Status` (`Empty`, `Running`, `Stalled`, `YourTurn { since, unread }`) and the `Indicator` it shows (`running`, `unread`, `idle`).
*   **Claude's-move line:** `Prompt`, `ToolResult`, `Continues`, `Sidechain`. **Turn-ending line:** `Reply`, `Question`, `Interrupt`, `ApiError`.
*   **Hosted:** ccm is running the session's `claude` in one of its terminals.

## The Problem

The status is derived from four sources that each see part of the truth: the `.jsonl` file (authoritative but blind to a question until it is answered), Claude Code's hooks (precise but often missed: 406 `UserPromptSubmit` to 14 `Stop` measured), ccm's PTY (a byte-rate busy meter and the Esc key), and Claude's own `OSC 7501` report (exact, Claude Code ≥ 2.1.295, hosted only). Each fix below patched one combination:

| Commit | What was wrong | Where it was patched |
|---|---|---|
| `73290c7` a pending question is the user's turn | `AskUserQuestion` stops with `tool_use`; read as "working" | `Event::awaits_user`, tail probe and full parse |
| `1e3994f` a cancelled turn is the user's turn | interrupt line read as a prompt | `awaits_user` |
| `8246e72` a stopped session is not stuck on "running" | API error line skipped; `stop_sequence`, `max_tokens`, `refusal` read as working | `is_activity_turn`, `awaits_user` |
| `faaf238` a long tool call keeps the running dot | 180 s backstop dropped a 20-minute build | `deriveStatus` (TS) and `desired_state` (Rust), separately |
| `58e8a3f` a quiet session can be marked read | "mark seen" read only the 60 s activity scan | `App.tsx` seen effect |
| `ff46908` a hosted session tracks claude, not its screen | a parked question read as running forever, then as nothing | both derivations, terminal busy meter |
| `9fb7b3d` a hook "running" phase survives tool lines | the turn's own lines handed the verdict back to the quiet-terminal guess | both derivations |
| `45c1976` every shape of interrupt ends the turn | marker without an id; Esc before the first token | `UserEvent::is_interrupt`, both derivations, PTY |
| `cc19165` a task notification ends the reply | compact view welded two replies together | `compactView.ts` (a render concern; for status a task notification is a `Prompt`) |

Others touched the same logic: `aaf48c5` (turn-completeness, not write recency), `df10877` (hooks), `41b8b4a` (Claude's report), `2f1ee52` (a new session before its first message).

The same rules live in three places that have already drifted: `sessionStatus.ts` `deriveStatus` (sidebar, Open tab, close guard), `status_file.rs` `desired_state` (published file), and the seen-time computation in `App.tsx`. They disagree today in three cases, listed under [Behaviour changes](#behaviour-changes).

## The machine

### Inputs

| Input | Source | Fed by |
|---|---|---|
| `Line { at, line }` | session file, classified by `Line::of(&Event)` | core: `parse::last_activity`, `summary::summarize` |
| `Hook { at, signal }` | `hook-events.ndjson`, classified by `HookSignal::of` | app: poller via `hooks::fold_into` |
| `Report { at, state }` | `OSC 7501` from ccm's PTY | app: PTY reader via `program_status::apply` |
| `Spawned`, `Output`, `InterruptKey`, `Exited` | ccm's PTY | app: `terminal.rs` (spawn, busy meter, Esc/Ctrl-C, teardown) |
| `Viewed { at }` | the user | frontend `set_last_viewed`, merged by maximum |

Because regions never read each other, the state after a run of inputs depends only on each source's own order (property `sources_interleave_freely`). That is what lets the app keep each region where its source lives, the hook map in the poller and the terminal registers on the PTY handle, and assemble a `SessionState` each tick without replaying events.

### Regions

This is `step`, arm for arm.

```mermaid
stateDiagram-v2
    state SessionState {
        state "File" as File {
            [*] --> FileEmpty
            FileEmpty --> ClaudesMove : claude's-move line
            FileEmpty --> UsersMove : turn-ending line
            ClaudesMove --> UsersMove : turn-ending line
            UsersMove --> ClaudesMove : claude's-move line
            ClaudesMove --> ClaudesMove : claude's-move line (re-dated)
            UsersMove --> UsersMove : turn-ending line (re-dated)
        }
        --
        state "Hooks" as Hooks {
            state "Running" as HookRunning
            [*] --> NoPhase
            NoPhase --> HookRunning : Prompted, Answered
            NoPhase --> Attention : Asked
            NoPhase --> Awaiting : Stopped
            HookRunning --> Attention : Asked
            HookRunning --> Awaiting : Stopped
            Attention --> HookRunning : Prompted, Answered
            Attention --> Awaiting : Stopped
            Awaiting --> HookRunning : Prompted, Answered
            Awaiting --> Attention : Asked
            HookRunning --> NoPhase : Reset
            Attention --> NoPhase : Reset
            Awaiting --> NoPhase : Reset
        }
        --
        state "ccm's terminal" as Terminal {
            [*] --> NotHosted
            NotHosted --> Hosted : Spawned
            NotHosted --> Gone : Exited
            Hosted --> Gone : Exited
            Gone --> Hosted : Spawned
            state Hosted {
                [*] --> NoReport
                NoReport --> Reported : Report working, blocked, done, idle, error
                Reported --> Reported : Report (another state)
                Reported --> NoReport : Report clear
            }
        }
        --
        state "View" as View {
            [*] --> NeverViewed
            NeverViewed --> ViewedAt : Viewed
            ViewedAt --> ViewedAt : Viewed (keeps the latest)
        }
    }
```

What each region records beside its state:

*   **File:** `at`, the newest turn line's time.
*   **Hooks:** `since`, when the session entered the phase (a repeat of the same phase does not re-date it, so a card's "your turn since" stays when it first appeared), and `last`, the newest signal's time, which decides whether the hook is still in force.
*   **ccm's terminal:** while hosted, `started_at`, `busy_at` (set by `Output`), `interrupt_at` (set by `InterruptKey`) and the report with its own `since`; once gone, `exited_at`. A `Report` while not hosted is ignored: the report lives on the PTY.
*   **View:** the latest time the user has seen; never moves back.

### Read-out

This is `verdict`, in order. The first source in force decides whether Claude is working (step 3–6).

| # | Step | Rule |
|---|---|---|
| 1 | Turn | `(at, users_move)` = the file's newest turn. File empty but hosted: `(started_at, true)`. File empty, not hosted: **Empty**. |
| 2 | Esc | Hosted, Claude's move, and `interrupt_at > at`: `(interrupt_at, true)`. Esc before the first token writes no marker and fires no hook. |
| 3 | Report | Hosted with a report: `working` → **Running**; `blocked`, `done`, `error` → waiting since the report's `since`; `idle` → no claim. |
| 4 | Hook | In force while `last >= at`, or the phase is running and it is Claude's move (the turn's own lines never refute a running phase). Running → **Running** if hosted, else while `now - max(last, at) < 180 s` and newer than any exit. Attention or awaiting → waiting since `max(since, at)`. |
| 5 | Terminal | Hosted, Claude's move: output within 10 s → **Running**; otherwise waiting since `busy_at` (a question the file records only once answered). |
| 6 | Backstop | Not hosted, Claude's move, `now - at < 180 s` and `at` newer than any exit → **Running**. |
| 7 | Out | Not running, and the user's move or a dated wait → **YourTurn** `{ since: wait or at, unread: viewed && since > viewed }`; otherwise **Stalled**. `seen_at`, the view that makes the session read: `max(at, since)` for YourTurn, `at` otherwise (0 for Empty). |

`Indicator`: `Running` → `running`; `YourTurn { unread: true }` → `unread`; everything else → `idle`.

### What a session shows

The same machine seen from the sidebar. Guards are abbreviated; the read-out above is exact. Every arrow is a row of the test `the_statechart_arrows`.

*   **alive** means: hosted, Claude printed output within 10 s (or its hook says running); not hosted, the line or hook is under 180 s old and newer than the terminal's exit.

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Empty
    Empty --> YourTurn : Spawned
    Empty --> YourTurn : turn-ending line
    Empty --> Running : claude's-move line [alive]
    Running --> YourTurn : turn-ending line
    Running --> YourTurn : Esc in ccm's terminal
    Running --> YourTurn : hook Asked or Stopped
    Running --> YourTurn : report blocked, done or error
    Running --> YourTurn : 10 s without output [hosted, no hook or report]
    Running --> Stalled : 180 s without a sign of life [not hosted]
    Running --> Stalled : report idle
    Running --> Stalled : terminal Exited
    YourTurn --> Running : claude's-move line [alive]
    YourTurn --> Running : hook Prompted or Answered [alive]
    YourTurn --> Running : report working
    YourTurn --> Stalled : terminal Exited [Claude's move]
    Stalled --> Running : claude's-move line [alive]
    Stalled --> Running : hook Prompted or Answered [alive]
    Stalled --> Running : report working
    Stalled --> YourTurn : turn-ending line
    state YourTurn {
        [*] --> Unread : since after the last view
        [*] --> Read : otherwise, or never opened
        Unread --> Read : Viewed up to seen_at
        Read --> Unread : a newer wait
    }
```

`Empty`, `Stalled` and `Read` all show as `idle`.

## Invariants

Each is a `proptest` property over random timelines of up to 40 inputs (gaps from 0 s, so same-second ties occur, to 400 s, past every timer), checked after every input and at several later times.

| Property | What it holds |
|---|---|
| `exactly_one_status` | One `Status` at a time; the indicator is that status's; `Empty` exactly when the file is empty and not hosted; `unread` exactly when `since` is after the view. |
| `never_opened_is_never_unread` | A session never opened in ccm never shows unread. |
| `marking_read_always_works` | Viewing up to `seen_at` makes any session read, and changes nothing but the read flag. |
| `a_turn_ending_line_ends_the_turn` | After a reply, question, interrupt or API error, with no report and no newer hook, the session is the user's from that line. |
| `an_esc_ends_the_turn` | An Esc in ccm's terminal while Claude has the move, with no report and no newer hook, makes it the user's turn from the keystroke. |
| `a_card_the_hooks_report_is_the_users_turn` | A question, plan or permission card the hooks just reported, with no report and no newer file line, is the user's turn. |
| `a_hosted_turn_runs_however_long_its_tools_take` | Hosted, hook running, Claude's move, no newer Esc: running at any later time. |
| `running_needs_a_sign_of_life` | Not hosted: never running 180 s after the newest input. Hosted with no running hook or report: never running 10 s after the last output. |
| `an_exited_terminal_is_not_running` | After ccm's terminal for the session exits, it is not running until a newer line or hook. |
| `sources_interleave_freely` | Reordering inputs across sources, keeping each source's order, gives the same state. |
| `the_tail_probe_and_the_full_parse_agree` | On random session files, `last_activity` (64 KB tail) and `summarize` (full parse) report the same turn, and both equal the machine's file region. |

Plain regression tests, one per commit in the table above, are built from each commit's real case (the same JSON lines and numbers).

**Same-second ties** are a policy, not a property: a hook in force at `last >= at` wins a tie with the file, as the hook relay was designed ("at least as new as the session file's last event"), and an Esc must be strictly newer than the file. The properties above assert only strictly ordered cases where the sources disagree.

## Behaviour changes

Everything else is unchanged; the published file's schema and rules stay as documented in the README.

**Bugs the properties expose**, each fixed in its own commit:

1.  **A session whose terminal exits mid-turn keeps "running" for up to 3 minutes.** Closing a terminal tab (or the window) while Claude works kills `claude`, but the session falls back to the not-hosted backstop: its last line is seconds old, so it reads as running until 180 s pass, in the sidebar and in `session-status.json`. Found by `an_exited_terminal_is_not_running` (minimal case: a prompt line, then `Exited` in the same second). Fix: the terminal region remembers `exited_at`; not-hosted evidence must be newer than it.
2.  **A second permission card in one turn never shows as the user's turn.** Hooks register `PostToolUse` only for `AskUserQuestion`/`ExitPlanMode`, so after the user approves one permission prompt the phase stays `attention` with its first `since`. The tool's result line then makes that `since` older than the file, and the next card (another `attention`, not re-dated) is ignored: a session running outside ccm reads as running for 180 s and then as nothing. Found by `a_card_the_hooks_report_is_the_users_turn` (minimal case: card, a file line one second later, a card in that second). Fix: the hook region keeps `last`, its newest signal, for freshness; a wait in force dates from `max(since, at)`, so the twin `PermissionRequest` and the OS notification still don't re-date a card; and a not-hosted running phase decays from `max(last, at)`.
3.  **The tail probe and the full parse disagree on a turn line without a timestamp.** `summarize` took the turn owner from it, `last_activity` skipped it. No such line occurs in the local corpus (0 of 694,837 turn lines), so nothing visible changes. Fix: a turn line needs a timestamp to be an input.

**The sidebar follows the published rules.** The TS and Rust derivations disagreed in three cases; the sidebar adopts the published file's rules, in a separate commit before the frontend switches to the backend's verdict:

*   *A session never opened in ccm* could show unread in the sidebar when a hook or the terminal dated its wait later than its last line (the sidebar defaulted "last viewed" to the last line). Never opened is never unread, as both designs intended.
*   *A stale hook "running" phase on a finished turn* (not hosted, past 180 s) showed nothing in the sidebar; the file's finished turn now stands, unread if unseen.
*   *Claude reporting `idle` after an Esc newer than the file:* the sidebar ignored the Esc and showed nothing, the published file counted the user's turn from the Esc. Both now count from the Esc, which the window where it was pressed marks seen at once.

## Where it runs

*   **Core.** `Line::of` is the only classifier of session-file lines; `Event::awaits_user` and `Event::is_activity_turn` delegate to it. `parse::last_activity` and `summary::summarize` fold lines into the file region.
*   **Poller (app, every 3 s).** Scans files touched in the last 60 s, folds new hook events into the hook regions (`Hook::step`), snapshots each terminal (`Hosted`: `started_at`, `busy_at`, `interrupt_at`, the report folded by `Report::step` on the PTY thread) and recent exits, and builds a `SessionState` per session it has a row for. It then mints a row for every other session whose verdict is not idle, so every non-idle session has a row. Each row carries its `Verdict`.
*   **`set_last_viewed`.** Merges the window's view times (maximum per session), recomputes every row's verdict at once from the cached discovery and broadcasts, so a session just read never flashes unread until the next tick. The poller stores its rows only once stamped, so this never reads them half-built.
*   **Published file.** `status_file::desired_state` maps rows' verdicts to `running` / `unread` / `idle`, with the same inclusion rules as before.
*   **Frontend.** Reads `indicator` and `seen_at` from each activity row: the sidebar dot, the Open tab's working flag, the close guard and the seen mark. A session with no row is idle. `deriveStatus` and its inputs (`busy`, `busyAt`, `hook`, `interruptAt`, `program`) leave the frontend; `showsUnread` (the open session in a focused window shows no dot) stays, as it is about what is on screen, not about the session.

## Files

*   **New:** `crates/core/src/session/status.rs`; `crates/core/tests/session_status.rs`.
*   **Core:** `session/event.rs` (`awaits_user`, `is_activity_turn` delegate), `session/parse.rs`, `session/summary.rs`, `Cargo.toml` (`proptest` dev-dependency).
*   **App:** `activity.rs` (stamp states, mint rows, verdicts), `commands.rs` (`SessionActivity`, `set_last_viewed`), `shared.rs` (stamped and derived rows), `lib.rs` (poller), `hooks.rs` (`fold_into` through `Hook::step`), `program_status.rs` (`apply` through `Report::step`), `terminal.rs` (exit times), `status_file.rs` (verdicts).
*   **Frontend:** `lib/sessionStatus.ts` (keeps `showsUnread`), `hooks/useActivity.ts`, `lib/closeGuard.ts`, `lib/openSessions.ts`, `components/Sidebar.tsx`, `App.tsx`, and their tests.

## Testing

*   `cargo test` (core: regression tests, statechart arrows, properties; app: status file, activity, hooks, terminal), `bash scripts/tests/guided_test.sh`, `npm --prefix crates/app/frontend test`, `npx tsc --noEmit`.
*   The agent copy on a sandbox `CLAUDE_CONFIG_DIR` with hand-written sessions and hook events: a running session, a finished unseen one, a card from the hooks, viewing clears unread.

## Non-goals

*   Changing the busy meter, the hook relay, the `OSC 7501` parser, or what the plugin registers.
*   Changing which sessions appear in `session-status.json` or its schema.
*   Changing the same-second tie policy.
*   A new state shown to the user. `Stalled` and `Empty` show as idle, as they do today.
