# Automations

An automation runs a script on a schedule. The script does its own work and may start agent sessions with `ccm session`. Builds on [Workspaces and repos](2026-12-23-workspaces-and-repos.md), [Workspace types](2026-12-25-workspace-types.md), [Per-session shim](2026-12-18-daemon-shim-hotswap.md) and [Grouped workers](2026-12-27-grouped-workers.md), which hold unless this file says otherwise.

## Problem

Recurring work (a daily stock check, an upstream sync, a backup) needs a schedule that survives sleep, reboot and daemon upgrades, a place for state between runs, and one view of what ran, what failed and what waits for an answer.

## Non-goals

Separate agent and script runners, a form editor, macOS notifications, replaying every missed slot (`missed = "all"`), event triggers, dependencies between automations, automations on remote machines, a history graph, a priority setting (scripts use `nice` or `taskpolicy -b`), and running before login.

## Workspace

- **One automation is one workspace.** `w/<id>/` holds `AGENTS.md`, `automation.toml`, the script, `state/` (memory kept across runs), `scratch/` and, when a repo is open, `worktrees/<repo>/`. Rename, archive and link are the workspace's own.
- **Type:** an optional harness file, `automation-kind`, holds the key of one kind in `space.toml`. It is read from the harness's `HEAD`, as `space.toml` is. Without it, automations use the space's default kind. `space.toml` and `registry.json` gain no field, so older `ccm` builds still read both. No kind is named in `ccm`'s source.
- **Membership:** a workspace is an automation when `automations.json` has a record for it. `ccm automation init`, the app's **+ New** and `ccm workspace create` with that kind say so explicitly. Clone, checkout and rules come first; the draft record is written in the final registry-locked step, just before the registry entry. Orphan cleanup takes the registry lock first and rereads both files.
- **Linked repo:** creation, `check_linkable`, `set_kind`, `ProjectsDoc::repo_of` and the app's link menu accept a repo for a `by_repo` kind or an automation, never the kb. `--repo` opens and links it.

```toml
command = ["python3", "run.py"]      # runs in the workspace root; no shell unless named
[[schedule]]                         # repeatable; none means manual runs only
cron = "0 9 * * *"                   # 5 fields; name = "am" sets CCM_AUTOMATION_SLOT; timezone = "Asia/Tokyo", default local
[policy]                             # every key optional, defaults shown
missed = "latest"                    # or "skip"; max_lateness = "6h" bounds it, unset has no bound
overlap = "skip"                     # or "cancel_previous"
timeout = "1h"                       # per attempt, awake time, paused while waiting
wake = "full"                        # or "any", which also runs in DarkWake
prevent_sleep = true
retries = 0                          # retry_delay = "15m"; stale_after = "48h" is off unless set
```

## Store (`<config-dir>/automations/`)

| File | Writer | Holds |
|---|---|---|
| `automations.json` | CLI, app, scheduler | The authority: `enabled`, applied config and SHA-256, schedule generation, consumed mark, `last_success_at`, `last_enabled_at`, unresolved findings, and the active run (config snapshot, attempt, phase, reports, session links, retry deadline, cancel intent, replacement slot) |
| `<id>/runs.jsonl` | Scheduler | Append-only history, keyed by run, attempt and transition, so a repeated append is ignored |
| `<id>/attempts/<run-id>-try<N>.{lock,start,exit}` | `ccm _run` | Lock held for `_run`'s lifetime, start marker, exit receipt |
| `<id>/logs/<run-id>-try<N>.log` | `ccm _run` | stdout and stderr, each line stamped with UTC time and stream |

- **Lock order:** archive lease → workspace → repos sorted by UUID → registry → todos → automations. A code path takes only what it needs, in this order, and holds no store lock while it waits for the daemon, a script or a turn.
- **Writes:** `store/json_file.rs` plus a directory sync. Unknown fields survive at every level and a newer `version` is refused. `runs.jsonl` drops a torn last line and compacts by atomic replacement.
- **Retention:** a log stops at 10 MiB with a marker. Logs stay for the newest 200 runs within 256 MiB per automation. History compacts to 2,000 runs plus unresolved ones, and keeps a session's link while its transcript exists. Attempt files go once settled.
- **Guard:** `store-edit` covers everything under `automations/`, naming `ccm automation`. A `space.toml` that cannot be parsed denies the call with `guard-error` instead of skipping `protected_files`.

## Scheduler

- **Owner:** the daemon whose PID launchd or systemd reports for the installed service, with default roots, a service definition that spares child processes, and `automations/scheduler.lock`. Only it claims, runs, cancels and takes reports. Any other daemon serves reads; `enable` and `run` then name `ccm daemon install`. The Linux unit gains `--login-env`.
- **Restarts:** a panic in the loop or the accept thread ends the process non-zero at once, so the service manager restarts it. **Reload** exits cleanly, and the caller waits up to 30 s for a daemon with another PID and start time. The outgoing daemon also leaves a detached helper that asks the service manager to start one, at most three times, if none appears, so a dead caller strands nothing. Reload, install and replacement checks count live `_run` processes as live sessions.
- **Reconcile** on startup, a store change, wake (`IORegisterForSystemPower`, sleep acknowledged at once), a clock jump, and every 60 s while anything is enabled or active. The loop's wait budget is the earlier of the machine's and the scheduler's deadline. Slots use `Clock::epoch_ms`.
- **Claim:** off the loop thread, under the registry and automations locks, recheck `enabled` (scheduled runs) and `archived_at`, then save the consumed mark, the active run and the history rows of slots that will not run in one write. Those rows leave the record once `runs.jsonl` is synced with them, so a crash in between only appends them again.
- **Slots:** one is identified by automation, schedule generation and UTC instant; schedules that share an instant make one slot, named by the first. Cron's two day fields match either when both are set. A fixed hour fires once in a repeated hour, and at the first valid minute after a skipped one; an hour of `*` or `*/n` follows elapsed time. `validate` rejects a schedule with no slot in ten years.
- **Consumed mark:** it never moves back with the clock. `apply` with a new schedule, `enable` and unarchive raise it to now, so none causes a burst. If it is over 24 h ahead of the clock, the automation shows **clock error**; `enable` acknowledges that and starts a new generation from now.
- **Policy order:** a slot up to 2 min late is on time. `missed` applies first, also to a pending slot that a newer one supersedes, then `overlap`. A retry counts as active. Its deadline is wall time, never further off than `retry_delay`. A run keeps the config it started with. Pausing cancels a slot that has not started; a started run and its retries finish.

```mermaid
stateDiagram-v2
    [*] --> Active: slot claimed or Run now
    [*] --> Missed: missed policy
    [*] --> Skipped: overlap = skip
    state Active {
        [*] --> Pending
        Pending --> Running: awake, start marker saved
        Pending --> Settling: launch failed
        Running --> Waiting: unanswered question
        Waiting --> Running: none left
        Running --> Settling: exit, timeout or loss
        Waiting --> Settling: exit or loss
        Settling --> RetryWait: failed, retries left
        RetryWait --> Pending: due
    }
    Active --> Missed: unstarted slot expires
    Active --> Canceling: cancel or cancel_previous
    Canceling --> Canceled: script and hosts gone
    Active --> Quiet: settled, success
    Active --> Attention: settled, success with a finding
    Active --> Failed: settled, no retries left
```

## Runner (`ccm _run`)

- **Process:** started like `ccm _shim`, in its own session with launch JSON on stdin. Its `0600` socket reuses the shim's peer check and short-path helper, as macOS allows 104 bytes. It owns the script's `ChildGroup`, log, timeout and sleep assertion, works on with no daemon, and outlives a lost readiness pipe. Pipes drain in 64 KiB chunks, also past the log cap.
- **Launch:** take the attempt lock, confirm the attempt is current, save the start marker (`_run` and script-group identities) whole and exclusively, then start the script. The exit receipt is saved before `Exited` is sent.
- **Recovery:** lock held, reattach, or keep the run active and retry while the socket is unreachable. Lock free with a receipt, settle by it. A marker alone is a failed attempt, "supervisor lost", once its group is gone. Neither means no script ran, so the same attempt launches again.
- **Settling** saves the outcome, appends history, then clears the active run. Recovery repeats any step safely. Precedence: `Canceled`; then timeout, lost supervisor, signal or non-zero exit; `report --failed`; `report --attention`; `report --quiet` or exit 0. A report is saved on the attempt before it is acknowledged, and refused once settling begins.
- **Cancel** saves `Canceling`, and for `cancel_previous` the newest replacement slot, before anything is signaled. It fences the attempt, ends the script's group (killing an unresponsive `_run`), closes linked hosts, and finishes only when both are gone. Until then it stays visible and blocks new runs. It never retries, and loses to a saved settlement. Timeout, and every failure before a retry, end linked hosts the same way; after any other exit they run on, unlinked from control.
- **Session context** is a typed `(automation_id, run_id, attempt)` on `Request::Spawn`, `ShimLaunch`, `ShimHello`, the journal and resume, beside a parent looked up by `PARENT_ENV` in `hosts/runner.rs`. The link is saved before the host starts and follows `JournalRekey`. Spawns, reports and questions from any attempt but the active one are refused or ignored.
- **Environment:** the login environment without root overrides, plus `CCM_AUTOMATION_ID`, `_RUN_ID`, `_ATTEMPT` and `_SLOT`, which join `SESSION_MARKERS`. Agents get the first three.
- **Waiting** is derived from every unanswered question on the active attempt's sessions, recomputed after each machine step and after recovery, and sent as an idempotent, acknowledged `SetParked`. `Hello` reports the attempt, parked state and awake time left. A question first asked with no daemon parks when one returns.
- **`ccm session wait --until-done`** has its own verdict: only a settled turn ends it, never a question, note or quiet spell, and it sets no quiet deadline and consumes no note. Success returns 0; failure, interruption or a closed host 3; `--timeout` 124. `--all` and `--idle` keep their meaning. Waits reconnect for up to 60 s per outage; spawns and reports are never replayed. Linked spawns and `until_done` send `protocol_min = 3` (`LINE_MAX` becomes 3) on the request itself, so an older daemon rejects them.
- **Sleep:** `PreventUserIdleSystemSleep` is held while the script runs, never while parked, and macOS frees it on a crash. Full wake is the graphics bit of `IOPMrootDomain`'s `System Capabilities`; unreadable counts as full and `doctor` says so. Waiting for wake uses no retry. Linux is always awake and holds no assertion.

## Attention

**Needs you** is any of: a question, until answered; a `failed` run, until opened or a later success; an `attention` run, until opened; stale, until a success; a clock error; a cancel that cannot finish. Unresolved runs are kept one by one, so a later run never hides an unopened finding, and opening one resolves only that one. A `--key` equal to an unresolved or the last resolved finding adds none. `attention` counts as success. Staleness runs from the later of the last success and last enable, and not while paused.

## Commands (`ccm automation`)

```text
init [--space S] [--repo R] [--name N]    validate|apply|enable|pause|get [<ref>]    next [<ref>] [--count N]
run [<ref>] [--slot NAME]    cancel <run-id>    ls [--space S] [--repo R] [--status S]    runs [<ref>] [--limit N]
logs <run-id> [--attempt N]    report --summary TEXT [--quiet|--attention|--failed] [--key K]    doctor
```

- All take `--json` with the existing error envelope. `<ref>` is an automation ID or any workspace reference, and defaults to `$PWD`'s workspace.
- **`apply` never enables.** It validates, snapshots the config and leaves `enabled` as it was, so a new automation stays paused for a trial `run`. The agent runs `enable` once the user confirms. `run` works while paused and obeys `overlap`. `validate` and `apply` name each error's key and line, and print the plain-English schedule and next three slots. `doctor` checks the service, scheduler lock, unapplied edits, missing scripts, orphan records, stuck cancels, clock and wake state.
- **Archive** refuses an enabled automation unless `--force`, and a live run or busy session always. It first asks the daemon to reserve the workspace: the daemon refuses if a run is active or a session other than the caller's is busy or starting, then admits no host, prompt or claim there until the connection closes. No answer refuses the archive. The archiving process also holds `w/<id>.archive.lock` from before it asks until the checkouts are gone, and admission refuses while it is held, so a daemon that replaces a crashed one admits nothing either. The kernel frees it if that process dies. Under the store locks it saves the pause, then `archived_at`; a crash between leaves it paused. Unarchive never enables.
- **Admission:** one `crates/core` check replaces the archived test in `check_spawn_cwd`. `Request::Spawn`, a cold `Request::Send`, the desktop's `ChatCommand::Send`, `enable` and every claim pass it, and each host start also honors reservations.

## App

Targets: `screenshots/automations/overview-sessions-inline.png` (its header's **Sessions** button left out) and `run-detail.png` (local, not committed). Layout is binding, sample text is not.

- **`Tab::Automations` (⌘5)** is badged with the count that needs you, which includes any automation whose session asks something, its run over or not. It has the search box, the Sessions tab's work selector, **+ New**, and rows under `NEEDS YOU`, `ACTIVE` and `PAUSED`. A row's schedule line ends in the count of its workspace's sessions, worded and coloured as a Workers count: amber `1 waiting`, green `1/2` at work, muted `3` at rest, nothing for none. The schedule gives way first. **+ New** reuses the popover and `first_send.rs`: one search over spaces and repos, skipped when the filter names one, nothing created before the first Send. `LazyTarget`, its draft key and `CreateWorkspace` carry `automation: true`.
- **Overview** opens on every row click. Header: **Run now**, **Pause** or **Resume**, **Details**, **⋯**. Below: the attention card, or "Not scheduled yet · Open chat" before the first `apply` and "Ready to enable" until the first `enable`; the schedule and workspace card with **Open in Zed**, noting unapplied edits; `WORKSPACE SESSIONS (N)`; and `RUNS` with an `All` filter and consecutive quiet runs folded. Under `cancel_previous`, **Run now** and **Re-run** stay on during a run and cancel it first. **`WORKSPACE SESSIONS`** always shows, with **+ New session**, and says so when there are none. A line has the session's dot, provider, title, what it asks or does now or else its latest prompt, age and model, and opens the transcript and composer with a breadcrumb back. Newest first, it lists every session that waits, works or is unread and the three newest at rest; `N older sessions` folds the others.
- **Run detail:** `← <automation> / Run #N`, status, **Re-run**, **Cancel**, `Attempt X of Y`, `SPAWNED SESSIONS` with **Open session →** (transcript and composer, with a breadcrumb back) and full-height `SCRIPT OUTPUT` that follows.
- **Isolation:** `SessionRow.automation` marks sessions in an automation workspace or linked to a run, and refreshes when either changes. One predicate drops them and their workspaces, promoted or not, before the Sessions tab matches workers, rolls up status, counts or builds its selector and **+ New**, which also leaves out the `automation-kind` type and typed paths into automation workspaces. Workspace chats are on the Overview, run sessions in their run. Open (⌘4) and Find (⌘3) show both.
- **Archive** on an enabled automation offers **Pause & archive**: `pause` on `ProjectAction::Archive`, apart from `force`, which still means open todos and empty sections.
- **Wire:** `Command::Automations` (`Load`, `Act`, `Runs`, `Log`) and its events need a local attachment and the `AUTOMATIONS` capability on both ends. Without both, the daemon strips `SessionRow.automation` and turns new outcomes into `Failed`, and the app never sends `pause` or `automation: true`. A disconnect fails pending actions; only reads are replayed.

## Modules

- **`crates/core/src/automations/`:** `config`, `cron` (adds `chrono-tz`), `plan` (pure decisions, under the `orch-machine-pure` rule), `store`, `history`. **`crates/orch/src/scheduler/`:** claims, dispatch, recovery, attention, `AutomationsDoc`.
- **`ccm-domain/src/backend/{automations,run}.rs`:** wire types. **`ccm-core/src/{run/,power.rs}`:** `_run` client and server, IOKit. **`crates/cli/src/automation/`:** verbs. **`ccm-ui/src/{list,state,views}/automations*`:** rows, state, views. `ccm-domain` and `ccm-core` stay Rune-free, only `crates/orch` reaches into `client/`, and modules stay near 500 lines.

## Invariants

| Condition | Result |
|---|---|
| Any crash, reload or clock change | A slot is claimed at most once per generation, and an attempt's script starts at most once |
| Any moment | At most one active run per automation, `Settling` and `Canceling` included |
| An archived workspace | No enabled automation, no claim and no host start |
| Daemon gone mid-run | The script, its log, timeout and receipt carry on |
| Parking acknowledged | The timeout is paused, no sleep assertion is held and `wait --until-done` sleeps |

## Verification

1. **Pure (`crates/core`):** `proptest` on `plan` over sleeps, reboots, clock moves, policies and exits, checking the invariants; cron with DST gaps and repeats; lock order; archive, enable, claim and orphan cleanup racing; an invalid `space.toml` denied.
2. **Daemon (`crates/orch/tests/offline/`):** real `ccm _run` with its clock and power state driven over a test channel, and `VirtualClock` with a new `rewind_wall`. Kill the daemon and `_run` at every saved step; panic each thread; reload with the caller killed; two questions at once; a rejected answer; a stale attempt that spawns, reports and asks; a crash after `report --quiet`; output without newlines; a long socket path; old peers.
3. **UI (`ccm-ui/tests/offline/`):** picture cases for each group, card and run state beside the targets; isolation of promoted, nested and remote workers; old daemons; `make perf`.
4. **Live (`make test-live`):** each CLI, spawned by a script, asks, parks the run, is answered and reports, across a reload. By hand: one lid-closed night with `wake = "full"`.

## Build slices

1. Guard fails closed, crash exits, reload recovery, reservations and the shared admission check.
2. `crates/core/src/automations/`, `automation-kind`, linking, archive rules, store guard, and `init`, `validate`, `apply`, `next`, `ls` and `get`.
3. `ccm _run`, power, scheduler, session context, line protocol 3, `wait --until-done` and the other verbs.
4. Wire capability, Automations tab, Overview, Run detail and isolation.
5. The harness's `automation-kind` and rules, then the `restic` job, whose LaunchAgent goes only once scheduled runs here have succeeded.
