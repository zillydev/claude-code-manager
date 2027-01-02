# Grouped Agent Workers

## Problem

When an agent delegates work via `ccm session spawn`, every worker lands in the sidebar as an independent top-level session. In real use, 68–76% of recent sessions are spawned workers across 2-level trees (up to 86 descendants per root), and finished workers trigger phantom `Unread` dots because the parent agent reads them over CLI instead of the user opening them in the app. Warm workers also crowd the Open tab (`⌘4`) and are closed by **Close idle**.

## Non-goals

- Inline expandable worker trees in the sidebar (rows stay flat and uniform so `virtual_rows`, `held_row`, and ⇧-range selection keep one row per visible item).
- Replacing Fork/Copy lineage (`⑂ Tree` stays about user forks and copies).
- Antigravity `/swarm` boards or built-in subagents (separate spec).
- Changing `ccm session` CLI verbs or journal schema beyond persisting parent edges durably.

## Data & Persistence

- **Durable spawn ancestry (`spawn-parents.json`):** `ParentsStore` in `ccm-core/src/persist/parents.rs` persists `child_id -> parent_id` atomically in `config_dir` (independent of `orch/journal`'s 7-day `journal_ttl_ms`). `crates/orch` records edges on `Entry::Spawned` and `Entry::Forked`, rekeys both keys and parent values on `Entry::Rekeyed` / `JournalRekey`, and backfills existing `orch/journal/*.jsonl` parent links on startup before `journal.startup()` prunes expired journals.
- **Row & wire contract:** `SessionRow` gains `#[serde(default, skip_serializing_if = "Option::is_none")] pub spawned_by: Option<SessionId>`, overlaid by `ccm-core`'s `Shared::refresh` from `ParentsStore` (reloaded when mtime/len changes). `SessionActivity` gains `#[serde(default, skip_serializing_if = "Option::is_none")] pub waiting_since_ms: Option<i64>` stamped by `Hosts` when entering `AwaitingInput`. Older daemons and clients remain wire-compatible.
- **Promotion state:** `SessionMeta` gains `#[serde(default, skip_serializing_if = "std::ops::Not::not")] pub promoted: bool`, with `MetaCommand::SetPromoted { session, promoted }`, 3-way merge in `merge.rs`, rekey carry-over, and remote-machine sync.

## Ownership, State Machine & Invariants (`ccm-domain/src/workers.rs`)

Every listed session has at most one **attention owner**: walk `spawned_by` up until reaching a session with `spawned_by.is_none()`, a `promoted == true` boundary, a missing (deleted) parent, or a cycle guard. Unpromoted sessions whose owner is another listed session or a deleted parent are **attached workers** and stay out of the sidebar; all others are top-level sidebar rows.

```mermaid
stateDiagram-v2
    [*] --> Attached: ccm session spawn (--parent)
    Attached --> Promoted: user sends message OR Keep in sidebar
    Promoted --> Attached: Return to workers
    Attached --> HiddenOrphan: parent deleted externally
    Attached --> [*]: deleted with parent or from its header menu
```

### Status & tier roll-up

| Owner state | Attached worker(s) | Sidebar dot & tier | Facts badge | Popover / Open |
|---|---|---|---|---|
| `Running` | 1+ `Running` | Green `Running` | `⛬ 4/86` (green) | Live rows unfolded at top |
| `Idle` (read) | 1+ `Running` / `Background` | Cyan `Background` | `⛬ 2/4` (green) | Owner stays in `Background` |
| `Unread` | 1+ `Running` | Blue `Unread` (wins) | `⛬ 2/4` (green) | Unread reply surfaces first |
| `Running` | `AwaitingInput` (< 2m, supervisor running) | Green `Running` | `⛬ 4/86` (amber) | Highlighted `waiting` row in popover |
| `Idle` / stopped | `AwaitingInput` (or ≥ 2m elapsed) | Amber `Waiting` | `⛬ 1 waiting` (amber) | Escalated; badge opens popover |
| Any | Worker finishes a turn | Unchanged (never `Unread`) | Active count drops | Moves under `▸ N finished` |
| `Idle` | All finished / `Cold` | Normal idle row | Muted `⛬ 27` | Direct children unfolded |
| Viewing worker | Any | Owner stays selected | `⛬ viewing <name>` | Header `[⛬ …]` + `Keep in sidebar` in header menu |
| Promoted | User messaged or kept it | Own top-level row | `⮌ from <parent>` | Normal `Unread`/tiers; owns its subtree |
| Deleted parent | Orphans remain on disk | Hidden from sidebar | — | Reachable via Find / deep link; never spills to sidebar |

Escalation checks the worker's **direct supervisor** (immediate `spawned_by` parent): if that supervisor is not `Running` (idle, stopped, failed, or missing) or the worker has been `AwaitingInput` for ≥ 120s (`waiting_since_ms` with client-observed fallback), escalate to the owner's `Waiting` tier and wake via `tx.wake_after`.

## UI Surface (`ccm-ui`)

- **Sidebar rows:** Top-level owners only (orphans whose parent was deleted stay hidden); row height never changes. Facts line adds a clickable workers indicator (`⛬ 4/86` active, `⛬ 1 waiting` amber, muted `⛬ 27` resting, the icon and whole count in one colour) using a distinct three-node icon (never `⑂`). Clicking the indicator opens that session and its Workers popover. While viewing an attached worker, its owner stays highlighted with `⛬ viewing <worker>` in the prompt slot.
- **Header & Workers popover (`⌘J`):** A `[⛬ 4/86]` / `[⛬ 27]` button left of `[⑂ Tree]` (only when workers exist) opens a popover as wide as Details (560 pt, or what a narrower pane leaves) matching the project selector's visual language: compact summary bar, uppercase section headers (`WAITING`, `RUNNING`, `FINISHED`) when live, full-bleed rows on vertical guide lines with overlaid fold chevrons and a check on the viewed worker, compact right-aligned `dot + model · ago` tails that stay whole while a long worker name truncates, keyboard nav (`↑↓ ←→ ↵ ⌘J`), and a key-hints footer.
- **Worker view & promotion:** Opening a worker (from popover, deep link `claude-code-manager://session/<id>`, or Find) shows its normal transcript directly (no extra banner strip) and reveals its owner in the sidebar with `⛬ viewing <name>`. Sending a message from the app's composer auto-promotes the worker (`SetPromoted { promoted: true }`); right-clicking its header offers **Keep in sidebar**, and a promoted worker's row menu offers **Return to workers**.
- **Filters, counts, Open tab, Delete:**
  - Footer reads `N/M sessions · K workers` (omitting `· K workers` when 0); Work picker counts and dots come from top-level rows only. An owner's dot carries its attached workers' activity to the owner's Work, and a Work only attached workers ran in has no dot.
  - The name, Work, provider, machine, tag and time filters test top-level rows only, so an attached worker never brings its owner into a filtered list. A promoted worker, or one whose parent is on another machine, is filtered as the row it is. A saved default `name:` or `dir:` Work no top-level row is in falls back to All, once its machine's sessions and meta are read. Find (`⌘3`) includes workers captioned `"worker of <owner>"`.
  - **Open tab (`⌘4`):** Folds live attached workers under their owner's card (`"+ N workers · M running"`), badge counts owners, and **Close idle** skips attached workers whose owner is live.
  - **Delete:** Deleting an owner includes its unpromoted attached descendants by default (`"Delete 1 session and 27 workers?"`), skipping promoted subtrees and refusing if any included worker is live/busy.

## Verification

- **L1 Pure domain (`ccm-domain`):** unit + `proptest` invariants in `workers.rs` covering cycles, depth-2+ trees, promoted subtree ownership split, escalation thresholds, unread suppression, and delete expansion.
- **L2 Persistence & daemon (`ccm-core`, `crates/orch`):** `ParentsStore` atomic write/rekey/backfill-before-prune tests; `SessionMeta::promoted` 3-way merge & rekey tests; wire-compat serde tests; `make test`.
- **L3 Headless UI & snapshots (`ccm-ui`):** offline tests for sidebar hiding/tiering, `⌘J` popover open/fold, breadcrumb/deep-link/auto-promote/return, Open tab folding & Close idle guard, delete confirm with workers, and dark/light PNGs compared 2× against `screenshots/grouped-workers/target.png`; `make perf`.
- **L4 Live smoke (`make test-live`):** verify real CLI spawns populate `spawn-parents.json` and survive daemon restart.
