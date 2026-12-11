# Session status as one state machine

*   **Author:** zillydev
*   **Status:** Proposed
*   **Date:** 2026-11-16

--------------------------------------------------------------------------------

## Overview

Every session in the sidebar carries a status dot: green and pulsing while Claude is working, accent-coloured when it is the user's turn and they haven't seen it yet, none otherwise. The Open tab, the close guard and `session-status.json` use the same three states: `running`, `unread`, `idle`.

That status is decided by one piece of logic that has been patched case by case at least nine times. This design replaces the patches with one explicit state machine in `crates/core`, `session::status`: an enum-typed state, one `step(state, &input) -> state`, and one `verdict(&state, now)` that every consumer reads. Property tests feed it random input sequences and check the invariants the patches were each restoring.

Terms:

*   **Input:** one signal about one session: a line of its session file, ccm ceasing to run it, the user viewing it, or what a process outside ccm says it is doing.
*   **Region:** the part of the state one source owns. Regions never read each other while stepping.
*   **Verdict:** the state read out at a moment: a `Status` (`Empty`, `Running`, `Stalled`, `YourTurn { since, unread }`) and the `Indicator` it shows (`running`, `unread`, `idle`).
*   **Claude's-move line:** `Prompt`, `ToolResult`, `Continues`, `Sidechain`. **Turn-ending line:** `Reply`, `Question`, `Interrupt`, `ApiError`.
*   **Hosted:** ccm runs the session's CLI. A hosted session's status is its host driver's run state; the machine decides every other session's.

## The Problem

The status is derived from three sources that each see part of the truth: the `.jsonl` file (authoritative but blind to a question until it is answered), ccm's PTY (a byte-rate busy meter and the Esc key), and Claude's own `OSC 7501` report (exact, Claude Code ≥ 2.1.295, hosted only). A fourth, Claude Code's hooks relayed by the `ccm-status` plugin (precise but often missed: 406 `UserPromptSubmit` to 14 `Stop` measured), was a source when the fixes below landed and is gone (`2026-11-20-remove-status-plugin-design.md`). Each fix patched one combination:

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
| `Line { at, line }` | session file, classified by `Line::of(&Event)` | core: `parse::last_activity`, `summary::summarize`; ccm-core's activity probe |
| `Exited { at }` | ccm stopped running the session (its CLI exited or its host was torn down) | ccm-core: `real/watch.rs` exit times |
| `Viewed { at }` | the user | ccm-core: the windows' view times, merged by maximum |
| `External { at, state }` | a process outside ccm holding the session (Agy's lock and recorded run state); `None` where the files can't say (Claude Code) | ccm-core's activity probe |

Because regions never read each other, the state after a run of inputs depends only on each source's own order (property `sources_interleave_freely`). That is what lets the caller keep each region where its source lives and assemble a `SessionState` on each read without replaying events (`persist/status/outside.rs`).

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
        state "Exit" as Exit {
            [*] --> NeverRun
            NeverRun --> ExitedAt : Exited
            ExitedAt --> ExitedAt : Exited (re-dated)
        }
        --
        state "View" as View {
            [*] --> NeverViewed
            NeverViewed --> ViewedAt : Viewed
            ViewedAt --> ViewedAt : Viewed (keeps the latest)
        }
        --
        state "Outside process" as External {
            [*] --> CantSay
            CantSay --> Held : External running or parked
            Held --> Free : External free
            Free --> Held : External running or parked
        }
    }
```

What each region records beside its state:

*   **File:** `at`, the newest turn line's time.
*   **Exit:** `exited_at`, when ccm last stopped running the session.
*   **View:** the latest time the user has seen; never moves back.
*   **Outside process:** `Running`, `IdleParked { since }` or `Free`; `None` where the provider's files can't say.

### Read-out

This is `verdict`, in order. The first source in force decides whether Claude is working (steps 2–3).

| # | Step | Rule |
|---|---|---|
| 1 | Turn | `(at, users_move)` = the file's newest turn. File empty: an outside process working → `(now, false)`, parked → `(since, true)`, neither → **Empty**; such a time is not published as a turn. |
| 2 | Outside | `Running` → **Running** on Claude's move, no backstop; `IdleParked { since }` → waiting since `since` on Claude's move; `Free` → not running. |
| 3 | Backstop | No outside word, Claude's move, `now - at < 180 s` and `at` newer than any exit → **Running**. |
| 4 | Out | Not running, and the user's move or a dated wait → **YourTurn** `{ since: wait or at, unread: viewed && since > viewed }`; otherwise **Stalled**. `seen_at`, the view that makes the session read: `max(at, since)` for YourTurn, `at` otherwise (0 for Empty). |

`Indicator`: `Running` → `running`; `YourTurn { unread: true }` → `unread`; everything else → `idle`.

### What a session shows

The same machine seen from the sidebar. Guards are abbreviated; the read-out above is exact. Every arrow is a row of the test `the_statechart_arrows`.

*   **alive** means: the line is under 180 s old and newer than ccm's last exit for the session, with no outside process saying otherwise.

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Empty
    Empty --> YourTurn : turn-ending line
    Empty --> YourTurn : outside process parked
    Empty --> Running : claude's-move line [alive]
    Empty --> Running : outside process working
    Running --> YourTurn : turn-ending line
    Running --> YourTurn : outside process parked
    Running --> Stalled : 180 s without a sign of life
    Running --> Stalled : Exited
    Running --> Stalled : outside process gone
    YourTurn --> Running : claude's-move line [alive]
    Stalled --> Running : claude's-move line [alive]
    Stalled --> Running : outside process working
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

Each is a `proptest` property over random timelines of up to 40 inputs (gaps from 0 s, so same-second ties occur, to 400 s, past the backstop), checked after every input and at several later times.

| Property | What it holds |
|---|---|
| `exactly_one_status` | One `Status` at a time; the indicator is that status's; `Empty` exactly when the file is empty and no outside process holds the session; `unread` exactly when `since` is after the view. |
| `never_opened_is_never_unread` | A session never opened in ccm never shows unread. |
| `marking_read_always_works` | Viewing up to `seen_at` makes any session read, and changes nothing but the read flag. |
| `a_turn_ending_line_ends_the_turn` | After a reply, question, interrupt or API error, the session is the user's from that line. |
| `running_needs_a_sign_of_life` | Unless an outside process says it is working, never running 180 s after the newest input. |
| `an_exited_host_is_not_running` | After ccm stops running the session, it is not running until a newer line or an outside process working. |
| `a_session_nothing_holds_is_not_running` | A session no outside process holds is never running, however fresh its last line. |
| `sources_interleave_freely` | Reordering inputs across sources, keeping each source's order, gives the same state. |
| `the_tail_probe_and_the_full_parse_agree` | On random session files, `last_activity` (64 KB tail) and `summarize` (full parse) report the same turn, and both equal the machine's file region. |

Plain regression tests, one per commit in the table above except those about ccm's own terminal (`ff46908`, `9fb7b3d` and the Esc half of `45c1976`, whose sources went with the Tauri app), are built from each commit's real case (the same JSON lines and numbers).

**Same-second ties** are a policy, not a property: a line must be strictly newer than ccm's exit to count as alive. The properties above assert only strictly ordered cases where the sources disagree.

## Behaviour changes

Everything else is unchanged; the published file's schema and rules stay as documented in the README.

**Bugs the properties expose**, each fixed in its own commit:

1.  **A session whose terminal exits mid-turn keeps "running" for up to 3 minutes.** Closing a terminal tab (or the window) while Claude works kills `claude`, but the session falls back to the not-hosted backstop: its last line is seconds old, so it reads as running until 180 s pass, in the sidebar and in `session-status.json`. Found by `an_exited_host_is_not_running` (minimal case: a prompt line, then `Exited` in the same second). Fix: the state remembers `exited_at`; file evidence must be newer than it.
2.  **The tail probe and the full parse disagree on a turn line without a timestamp.** `summarize` took the turn owner from it, `last_activity` skipped it. No such line occurs in the local corpus (0 of 694,837 turn lines), so nothing visible changes. Fix: a turn line needs a timestamp to be an input.

**The sidebar follows the published rules.** The TS and Rust derivations disagreed; the sidebar adopts the published file's rules, in a separate commit before the frontend switches to the backend's verdict:

*   *A session never opened in ccm* could show unread in the sidebar when the terminal dated its wait later than its last line (the sidebar defaulted "last viewed" to the last line). Never opened is never unread, as both designs intended.
*   *Claude reporting `idle` after an Esc newer than the file:* the sidebar ignored the Esc and showed nothing, the published file counted the user's turn from the Esc. Both now count from the Esc, which the window where it was pressed marks seen at once.

## Where it runs

*   **Core.** `Line::of` is the only classifier of session-file lines; `Event::awaits_user` and `Event::is_activity_turn` delegate to it. `parse::last_activity` and `summary::summarize` fold lines into the file region.
*   **ccm-core (`persist/status/outside.rs`).** For every session no host runs, `Outside::verdict` assembles a `SessionState` from the activity probe (newest turn, awaiting input, Agy's holder), the exits `real/watch.rs` recorded and the user's last view, and reads its verdict. The catalog shows it as the row's state; the published `session-status.json` maps it to `running` / `unread` / `idle`. A hosted session takes its host driver's run state instead.

## Files

*   `crates/core/src/session/status.rs`; `crates/core/tests/session_status.rs`.
*   Core: `session/event.rs` (`awaits_user`, `is_activity_turn` delegate), `session/parse.rs`, `session/summary.rs`.
*   ccm-core: `persist/status/outside.rs`, `persist/status.rs`, `real/poller.rs`, `real/watch.rs`, `real/catalog.rs`.

## Testing

*   `make test`: core's regression tests, statechart arrows and properties; ccm-core's status-file and catalog tests.

## Non-goals

*   Changing which sessions appear in `session-status.json` or its schema.
*   Changing the same-second tie policy.
*   A new state shown to the user. `Stalled` and `Empty` show as idle, as they do today.
