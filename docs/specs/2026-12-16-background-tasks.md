# Running Background Tasks in the Dock (v1)

## Goal and scope

Surface the actual background shells, subagents, timers, and workflows a live session is running in the chat dock without shifting transcript height.

- **In scope (v1):** Structured live task inventory for **Claude** and **Agy**, per-task **Stop** for **Claude**, and the Option B activity-row chip + upward dock panel in `ccm-ui` (pinned target in `screenshots/feat-916b-background-tasks/`).
- **Out of scope (v1):** Expanded inline live-output tailing, jump-to-tool-call navigation, child subagent session view, and Codex background terminal enumeration.

## Domain contract (`ccm-domain`)

Preserve `Activity.background: u32` as the aggregate liveness count so existing serde snapshots, `crates/orch` (`ccm session wait --idle`, `ls`), sidebar running dots, Close-idle guards, and between-turn Stop routing remain unchanged.

Add `#[serde(default)] pub background_tasks: Vec<BackgroundTask>` on `Activity`:

```rust
pub struct BackgroundTask {
    pub id: String,
    pub kind: BackgroundTaskKind,         // Shell, Subagent, Timer, Workflow, Other
    pub title: String,
    pub detail: Option<String>,           // literal command or subagent progress
    pub started_at_ms: Option<i64>,
    pub relation: BackgroundTaskRelation, // Waiting, Daemon, Running
    pub can_stop: bool,
    pub tool_use_id: Option<String>,
}
```

- Drivers report the inventory as `ChatEvent::BackgroundTasks { tasks }`; `TurnClock` (`machines/host/clock.rs`) folds it like `Detached`, so `stamp()` writes it into every row through the turn's end (`between_turns()` keeps it too) and derives `background = max(driver.background, background_tasks.len() as u32, detached as u32)`.
- `ChatSnapshot` replays `activity` (including `background_tasks`) atomically on window attach; host exit resets the clock, clearing both `background` and `background_tasks`.
- `ChatCommand::StopTask { task }` goes through `Backend`'s chat command path and `Hosts` to the live driver as `DriverInput::StopTask`; a host with none, or a CLI that refuses, answers `Refused { what: STOP_TASK }`. Provider control handles stay private in `ccm-core`.

## Provider adapters (`ccm-core`, `crates/core`)

### Claude

- **Authoritative membership:** `system/background_tasks_changed.tasks[]`, excluding entries with `ambient == Some(true)`. Slow foreground Bash calls emit `task_started` with `is_backgrounded: false` and must not enter the list.
- **Metadata joins:** Enrich tasks by `task_id` from `task_started` (`tool_use_id` joined to tracked `Bash` `input.command` / `Agent` `subagent_type` & `description`) and `task_progress` (`last_tool_name` / `summary`). Use `start_time` (Unix ms) when present, falling back to first-seen arrival time. Map `local_bash` → `Shell`, `local_agent` / `remote_agent` → `Subagent`, `local_workflow` → `Workflow`, unknown strings → `Other`. All entries carry `relation: Running` and `can_stop: true`.
- **Activity label fix:** Between turns with running background tasks, leave `Activity.label` as `None` (rather than `"background"`) when `background_tasks` is non-empty so `row_line` renders `ended()` (`Done in <dur>`) beside the chip instead of hiding it behind `"Claude is working in the background"`.
- **Per-task Stop:** Send `{"type":"control_request","request_id":...,"request":{"subtype":"stop_task","task_id":...}}`. Verified on `claude 2.1.347` for background Bash (between turns and mid-turn without interrupting foreground turns) and background Agent (triggers an automatic parent follow-up turn). Because `task_updated`/`task_notification`/`background_tasks_changed` arrive before `control_response` and `stop_task` returns `{}` even for stale IDs, confirm removal solely from `background_tasks_changed`.

### Agy

- **Live SQLite inventory (host-scoped):** While an Agy host is live, query `conversations/<id>.db` (`steps WHERE step_type = 132 AND status = 2 AND length(task_details) > 0`, decoding `task_details` fields `1` id, `4` description, `6` `is_daemon`, `7` title, `8` `moved_to_background_at`, plus `metadata` `1` created_at and `4.1`/`4.2` toolCallId/toolName) and `brain/<parent>/.system_generated/subagents/<child>.json` joined against `conversation_summaries.db` (extending summary reads to expose child rows and `not_fully_idle`).
- **Classification:** Map `run_command` → `Shell`, `schedule` → `Timer`, `run_workflow` → `Workflow`, child manifest → `Subagent`. Set `relation = Waiting` for non-daemon steps (`is_daemon == false`) and active child subagents (`status == RUNNING` or `not_fully_idle == 1`); set `relation = Daemon` for `is_daemon == true`. Set `can_stop: false` (Agy 1.5.31 ACP exposes only whole-tree `session/cancel`).
- **Refresh cadence:** `Reconciled` reads the tasks on ACP `tool_call` / `tool_call_update` boundaries, turn edges, detached stretches and disk syncs, and owns a poll (`watch_tasks`, `WAL_POLL`) of the conversation database's and `conversation_summaries.db`'s `DbStamp`s while a turn, detached work or a listed task exists, so a step or subagent that ends with no wire event and no transcript view (a headless `crates/orch` host) still leaves the list; it stops when the host exits. Never re-render full transcripts or poll per 1 Hz clock tick. Scope all live rows to the active host generation so stale rows after a hard kill never appear as live.
- **Fallback:** When `Detached(true)` is active with no identified SQLite task rows, keep `Activity.background >= 1` and the existing `"Agy is working in the background"` phrase with no empty chip.

## Dock UI and interaction (`ccm-ui`)

### Activity row (`ACTIVITY_H = 24 pt`, zero layout shift)

- Pin a 20 pt chip (`radii::CONTROL`, `p.hover`, `font.t.meta`) to the far right of the activity row, placing the turn clock to its left during active turns so ticking digits never shift the click target.
- **Chip labels:**
  - 1 task between turns: `[<kind> <title> · <elapsed>]` (capped at `CHIP_MAX_W`).
  - 2+ tasks, or any task during an active turn: `[● N running]` (working dot mid-turn, warning dot between turns).
  - Narrow pane (`chat_narrow`, `< 30 em`): `[● N]`.
- **Left phrase:**
  - Between turns with tasks: amber still dot + dim `Done in <dur>`.
  - Agy open turn with `Waiting` tasks and no active streaming step: working dot + `Waiting on <title>` (1 waiting task) or `Waiting on N tasks` (2+).

### Upward dock panel

- Reuse `slash::surface` (extended with `Align::End`), `hard_scrolling`, and `close_outside`; register as `OverlayKind::Menu` so `Esc` closes the panel before Stop can fire, and close automatically when a request card arrives.
- **Row order & stability:** Show newest tasks at the top so upward growth never moves existing rows. Keep tasks that finish while the panel is open visible and dimmed in place with a terminal badge (`done` / `stopped`) until the panel closes so Stop targets never shift under the pointer.
- **Row layout:** Kind icon (shell / subagent / timer / workflow), title, optional `waiting` / `daemon` / terminal badge, second line (`detail` in `mono_chip` for commands or muted UI text for subagent progress), right-aligned tabular elapsed clock, and (when `can_stop`) a 22–24 pt `SQUARE_FILLED` Stop button (muted at rest, danger on hover).
- **Stop interaction:** Single click (or `⌘⌫` on highlighted row) marks the task `Stopping…` and dispatches `StopTask`; clears once the task leaves `background_tasks` (restores `■` on error or timeout). Omit Stop entirely when `can_stop == false`.
- **Keyboard:** `⌥J` toggles the panel while keeping composer focus (matching `⌥P`); `↑/↓` move row selection; `⌘⌫` stops the highlighted stoppable task (plain `Backspace` stays in the draft); `Esc` closes the panel. Add `⌥J` to the `⌘/` keys sheet.

## Verification

- Unit and state-machine tests covering serde compatibility, `TurnClock::between_turns()`, Claude `background_tasks_changed` + `task_started` + `stop_task`, Agy SQLite task + subagent classification, and `row_line` / overlay focus rules.
- Headless Rune picture cases: 1 task between turns, multiple tasks mid-turn, expanded panel (dark & light), narrow pane, and Agy waiting/daemon read-only panel.
- Gates: `make test` (`scripts/check`, fmt, clippy, root + client offline tests, `check-structure.sh`), `make test-live` (Claude + Agy), and 2× cropped PNG inspection beside the pinned mockups.
