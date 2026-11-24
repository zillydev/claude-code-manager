# Antigravity CLI (`agy`) support — design

*   **Author:** zillydev
*   **Status:** Proposed
*   **Date:** 2026-11-24

--------------------------------------------------------------------------------

## Overview

Add first-class support for Antigravity CLI (`agy`) sessions stored under `~/.gemini/antigravity-cli` alongside Claude Code sessions, with full Manager parity: browsing, live status dots, hybrid transcript rendering, rich tool cards/diffs, live tailing, in-session and global search, bookmarks, tags/aliases/notes, arbitrary-step forking with lineage and mark ticks, permanent deletion, multi-window hosting, `ccm session` CLI commands, and an embedded `agy` terminal tab.

Desktop Antigravity App sessions (`~/.gemini/antigravity`) are out of scope. Every feature works identically across both providers except the embedded terminal itself (`agy` TUI vs `claude` TUI) and a short list of platform facts `agy` does not persist (`!` bash mode, `bashEditDiff`, `cache_creation_tokens`, rewound branches, and forking past subagent invocations).

Basis: empirically verified 2026-11-24 against `agy` 1.5.15 (`~/.gemini/antigravity-cli`) across live multi-turn, parallel-tool, background-task, interrupt, compaction, subagent, fork, delete, and PTY experiments.

## Product decisions

| Area | Decision |
| --- | --- |
| **Session scope** | `agy` CLI (`~/.gemini/antigravity-cli`) only; Desktop App summaries imported into `conversation_summaries.db` (`app_data_dir = 'antigravity'`) are excluded. |
| **Row indicator (1A)** | Tiny 12 px monochrome provider glyph (Claude mark / Antigravity mark, with tooltip) directly before the project name on every sidebar row. Always shown, even when only one provider has sessions. |
| **Provider filter (2B)** | Compact icon button beside the Clock icon in `SessionFilters` (`All providers` / `Claude Code` / `Antigravity (agy)` via the same `Dropdown` + `FilterMenu`, accented when filtered, cleared by the single `✕`). Always shown, even when only one provider has sessions. Global Find adds `provider:claude` / `provider:agy` with autocomplete. |
| **`+ New` flow (3C)** | Split button (`+ Claude ▾` / `+ Agy ▾`) in the sidebar filter bar. Clicking the main half opens the existing `+ New` popover for the last-used provider; clicking `▾` picks `New Claude session…` or `New Agy session…` and opens the popover for it. |
| **Settings → Sessions (4A)** | One `Sessions` section split into `Claude Code` (existing *Skip even protected permission prompts*) and `Antigravity (agy)` (*Execution mode*: `Default` / `Auto` / `Accept edits` / `Plan`; *Auto-approve tool permissions* `--dangerously-skip-permissions`; *Terminal sandbox* `--sandbox`; optional *Binary override*). |
| **In-PTY session switches** | Out of scope — we do not track or rebind `/new`, `/fork`, or `/resume` typed inside an embedded `agy` terminal. Only the initial `pending:<nonce> → <uuid>` bind on `+ New` is handled. |
| **Fork `custom_title`** | Stored in `session-meta.json` `alias`, matching `claude-manager`'s existing non-invasive rename model. |
| **Deletion** | Permanent deletion for `agy` sessions (no trash/restore bundle for now), with two-step confirmation matching Claude's delete UX and a lock-free `F_GETLK` guard against deleting an open session. |

## On-disk format & strict CLI filtering

`agy` resolves `~/.gemini/antigravity-cli` strictly from `HOME` (root `agy` rejects `--gemini-dir` and ignores `ANTIGRAVITY_*` env vars). For `claude-manager` discovery and test isolation, `CCM_AGY_ROOT` overrides the default `~/.gemini/antigravity-cli`.

Per-session files under `<agy_root>`:

```text
<agy_root>/
├── conversation_summaries.db           # SQLite WAL: conversation_summaries, conversations_fts (contentful FTS5), conversation_parents
├── jetbox_summaries_proto.pb           # Protobuf repeated field 1 map {1: uuid, 2: CascadeTrajectorySummary}
├── cache/conversation_metadata.json    # Keyed by conversations.<uuid>
├── cache/last_conversations.json       # Last conversation pointer for `agy -c`
├── history.jsonl                       # Optional prompt history lines carrying conversationId
├── conversations/<uuid>.db (+-wal/-shm)# Canonical store: plain unencrypted protobuf blobs, zero DB checksums/signatures
├── annotations/<uuid>.pbtxt            # Optional title annotation
├── presence/<uuid>.lock                # Advisory BSD flock file (0 bytes)
└── brain/<uuid>/
    ├── .user_uploaded/                 # User-pasted/attached images
    └── .system_generated/
        ├── logs/
        │   ├── transcript_full.jsonl   # Lossless per-step JSONL export (flushed atomically per \n)
        │   └── media/                  # Tool-returned media (e.g. read_file on PNG)
        ├── steps/<step_index>/output.txt # Untruncated step output (including completed background run_command)
        ├── subagents/<sub-uuid>.json   # Subagent manifest ({conversationId, subagentDescriptor, spawnStepIndex})
        └── messages/<msg-uuid>.json    # Optional structured async message metadata
```

**Strict CLI filter invariant:** `agy`'s `ServerBackend.fallbackConvImportDirs` copies Desktop App summaries into `~/.gemini/antigravity-cli/conversation_summaries.db` with `app_data_dir = 'antigravity'`, `raw_summary = NULL`, and **no** local `conversations/<uuid>.db`. Discovery MUST require BOTH a local `conversations/<uuid>.db` file on disk AND `app_data_dir = 'antigravity-cli'` (when matched against `conversation_summaries.db`), and exclude subagent conversations (`parent_conversation_id != ''` or `nesting_depth > 0`). Requiring `conversations/<uuid>.db` on disk also immunizes discovery against any summary row an already-running `agy` flushes back after deletion.

**Canonical `SessionSummary.file_path`:** For `agy`, `file_path` is always `<agy_root>/conversations/<uuid>.db` (not `transcript_full.jsonl`). That file exists even for 0-step sessions (so `path_exists` works), lets every `file_path`-taking Tauri command and `ccm session <path>` infer `Provider::Agy` unambiguously, and deterministically derives `brain/<uuid>/.system_generated/logs/transcript_full.jsonl`.

## Architecture

### Core `Provider` & `Roots` (`crates/core`)

Introduce `pub enum Provider { Claude, Agy }` (`#[serde(rename_all = "lowercase")]`, serde default `Claude`) on `SessionSummary` and `RenderedSession`, and `Roots { pub claude: Option<PathBuf>, pub agy: Option<PathBuf> }` in `store::paths`:

- `claude`: `$CLAUDE_CONFIG_DIR` else `~/.claude` (when present).
- `agy`: `$CCM_AGY_ROOT` else `~/.gemini/antigravity-cli` (when present; silently skipped when absent so Claude-only users pay zero cost).

Split `crates/core/src/store/` into `store/claude.rs` (existing logic) and `store/agy/`:

| Module | Responsibility |
| --- | --- |
| `store/agy/proto.rs` | ~150-line zero-dependency protobuf wire-format decoder/encoder (varints, packed varints, length-delimited fields, verbatim unknown-field passthrough — no `prost`). |
| `store/agy/presence.rs` | Lock-free `is_locked(path) -> bool` via `libc::fcntl(O_RDONLY, F_GETLK, F_WRLCK)` on `presence/<uuid>.lock` (returns `F_WRLCK` while a live `agy` holds it and `F_UNLCK` immediately on exit or `SIGKILL`, without ever acquiring a lock). |
| `store/agy/discover.rs` | `dir_signature` (stat-walks `conversations/*.db{,-wal}` and `conversation_summaries.db{,-wal}`, ~1 ms, zero SQLite opens when unchanged), `discover` (SQLite summaries intersected with local `.db`s + mtime-keyed cache), and `scan_activity`. |
| `store/agy/transcript.rs` | Hybrid reader (`transcript_full.jsonl` + read-only `conversations/<uuid>.db`), deterministic `UUIDv5` step addressing, `RenderedSession` / live-tail projection, and `GlobalFind` / `message_previews` / `message_snippets`. |
| `store/agy/fork.rs` | WAL-safe arbitrary-step fork via `rusqlite::backup::Backup`, protobuf/table truncation, cross-cwd workspace rewrite, `parent_references` append, subagent guard, and `brain/` pruning. |
| `store/agy/delete.rs` | Permanent delete of files, `conversation_summaries.db` rows, `jetbox_summaries_proto.pb`, `cache/*.json`, and `history.jsonl`, guarded by `presence::is_locked`. |

**SQLite dependency:** Add `rusqlite = { version = "0.32", features = ["bundled", "backup"] }` to `crates/core/Cargo.toml`, with `[profile.dev.package.libsqlite3-sys]` and `[profile.dev.package.rusqlite]` set to `opt-level = 3` in the workspace `Cargo.toml` so debug builds stay fast. All read paths open DBs with `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX` and `PRAGMA busy_timeout = 2000`.

### Deterministic step IDs & lineage invariants

`agy` steps are indexed by sequential integer `step_index` (`steps.idx`), not per-message UUIDs. To integrate cleanly with `Uuid`-typed bookmarks, search jumps, fork cutoffs, Mark Lane ticks, Lineage Tree, and `ccm session`, mint deterministic IDs:

- `agy_step_uuid(cid: Uuid, step_index: u64) -> Uuid = Uuid::new_v5(&AGY_STEP_NS, format!("{cid}:{step_index}"))`.
- Because `cid` is included in the hash input, step IDs never collide across sessions in `LineageTree.tsx`'s snippet map.
- **Fork lineage invariant:** Native `/fork` and our external fork both append rows to `parent_references(idx, data)` (`idx = 0` grandparent, `idx = 1` direct parent). Discovery MUST read `ORDER BY idx DESC LIMIT 1` where field `5 == 2` (FORK). For a fork `B` cut from parent `A` at step `K`:
  - `B.forked_from = Some(A)` (field `6`: `parent_cascade_id`)
  - `B.forked_from_message = Some(agy_step_uuid(A, K))` (uses parent `A`'s `cid`, matching `A`'s turn `uuids` for Mark Lane ticks and Lineage Tree jumps)
  - `B.fork_boundary = Some(agy_step_uuid(B, K))` (uses child `B`'s `cid`, matching `B`'s turn `uuids` for `ForkOrigin`)
  - `B.fork_label`: first typed user prompt after step `K`, else `None`.

## Hybrid transcript rendering & live tail

### Why hybrid (`transcript_full.jsonl` + read-only `.db`)

`transcript_full.jsonl` flushes atomically per `\n`-terminated step and gives fast streaming/live-tailing and `GlobalFind` line prefiltering, but three verified gaps require read-only enrichment from `conversations/<uuid>.db`:

1. **Esc-canceled steps are omitted from JSONL:** Interrupting a `run_command` writes DB `status = 6 (CANCELED)` but omits that `step_index` from `transcript_full.jsonl`, leaving a gap (`1 -> 3`) that breaks naive sequential pairing.
2. **Backgrounded `run_command` freezes at `RUNNING` in JSONL:** DB `steps.status` updates in-place to `3 (DONE)` and `.system_generated/steps/<idx>/output.txt` gets the final output, while JSONL stays `status: "RUNNING"`.
3. **Metadata missing from JSONL:** `cwd` (`trajectory_metadata_blob` field `1.1` / `7`), `git_branch` (field `1.4`), `/rename` title (`conversation_summaries.db.title`), and `call_id` live outside JSONL.

**Exact tool-call pairing:** In `conversations/<uuid>.db`, `PLANNER_RESPONSE` (`step_type = 15`) stores `call_id` at `step_payload.20.7.1` and `GENERIC` (`step_type = 132`) stores the matching `call_id` at `metadata.4.1` (verified 100% across Gemini and Claude models, all tested tools, errors, and cancels). When DB `call_id`s are absent (e.g. unit-test JSONL-only fixtures or a future schema shift), fall back to `step_index`-offset pairing (`k = generic.step_index - planner.step_index - 1`, `0 <= k < tool_calls.len()`) with synthetic ID `agy_step_<planner_idx>_<k>`.

**Zero-step sessions:** A brand-new `conversations/<uuid>.db` can have `0` steps and no `transcript_full.jsonl` yet. `open_session` returns an empty `RenderedSession` and watches `brain/<uuid>/.system_generated/logs/` (creating/waiting until `transcript_full.jsonl` appears).

### Step mapping to `RenderedTurn` / `RenderedBlock` / `SessionStats`

| `agy` step | DB `step_type` | Rendered output |
| --- | --- | --- |
| `USER_INPUT` | `14` | Unwrap `<USER_REQUEST>…</USER_REQUEST>`, drop `<ADDITIONAL_METADATA>` and `<USER_SETTINGS_CHANGE>`. Single-line `/…` becomes `RenderedTurn::Command`; otherwise `RenderedTurn::User`. Load `media[]` (plain paths under `.user_uploaded/`) into `RenderedImage`. |
| `PLANNER_RESPONSE` | `15` | Merge consecutive `PLANNER_RESPONSE` + paired `GENERIC` steps into one `RenderedTurn::Assistant` (`uuid` = first step, `uuids` = all merged steps, `fork_uuid` = last merged step including paired tool results). Split trailing `-(low\|medium\|high\|xhigh\|max)` from `model` into `model` + `effort`. Non-empty `thinking` → `RenderedBlock::ThinkingSummary` (never `RenderedBlock::Thinking`, which `Transcript.tsx` hides). Non-empty `content` → `RenderedBlock::Text`. Each tool call → `RenderedBlock::ToolCall`. |
| `GENERIC` | `132` | Attach as `ToolCallResult` via DB `call_id` (fallback: `step_index` offset). Strip duplicate `Created At: …\nCompleted At: …\n` headers. `is_error = status == "ERROR" \|\| db_status == 7`. For DB `status == 6 (CANCELED)`, synthesize `[Canceled by user]` (`is_error: true`). For frozen `RUNNING` steps whose DB `status == 3`, backfill from `.system_generated/steps/<idx>/output.txt`. Load `media[]` (`file://` URIs) into `result.images`. |
| `SYSTEM_MESSAGE` | `101` | Standalone regex over `[Message] timestamp=… sender=… priority=… content=…` (works without `.system_generated/messages/*.json`): hide non-`[Message]` reminders and `sender=system`; `sender=<cid>/task-<N>` → shell `TaskNotification` (`completed`/`failed` by exit code); `sender=<subagent-uuid>` → agent prose `TaskNotification` (summary `"Agent <Role> finished"` so `proseTask()` renders Markdown). |
| `CHECKPOINT` | `23` | Emitted on `/compact`: emit `RenderedTurn::Compaction { messages_before }` + `RenderedTurn::Summary { timestamp, content }`, and mark pre-compaction turns `editable: false`. |

**Token accounting (`SessionStats`):** In `agy`, `input_tokens` is fresh non-cached input and `cache_read_tokens` is cached input (verified across Gemini and Claude models):

- `tokens.input = sum(step.input_tokens)`
- `tokens.output = sum(step.output_tokens)`
- `tokens.cache_read = sum(step.cache_read_tokens)`
- `tokens.cache_creation = 0` (omitted when zero in `StatsPanel`)
- `context_tokens = last_planner_step.input_tokens + last_planner_step.cache_read_tokens` (excluding `CHECKPOINT` summarizer turns from `context_tokens`, while keeping them in lifetime `tokens`).

**Tool-specific frontend & `display.rs` / `reader` parity:**

- `edit_file` (`Path`, `Target`, `Replacement`), `write_file` (`Path`, `Content`), plus legacy `replace_file_content`, `multi_replace_file_content`, `write_to_file` → `toolDiff.ts` syntax-highlighted word diffs + `display.rs` front-truncated path summary + `reader::files()`.
- `run_command` (`CommandLine`, `toolSummary`, `BypassSandbox`, `IsDaemon`) → `bashBody.ts` highlighted shell block + `AnsiText` output + `sessionNames.ts` background task ID extraction + `reader::commands()`.
- `ask_question` (`questions: [{question, options: string[], is_multi_select?}]`; results `A1: <opt>`, multi `A1: A, B`, dismissed `A1: User Skipped`) → `askQuestion.ts` (`AskBody` + user-side `AskAnswer` bubble + `unansweredOutcome`) and add `"ask_question"` to `USER_BLOCKING_TOOLS`.
- `invoke_subagent` (`Prompt`, `Role`, `TypeName`) & `send_message` (`Recipient`, `Message`) → `agentCall.ts` prose brief/chips + `subagents.rs` reading `.system_generated/subagents/<uuid>.json` and the subagent's first `PLANNER_RESPONSE` model/effort.
- `read_file` / `view_file` / `grep_search` / `find_by_name` / `list_dir` / `search_web` / `read_url_content` / `run_workflow` / `manage_task` / `update_steps` → PascalCase summary keys in `display.rs::tool_input_summary()`, Python fence in `workflowCall.ts`, and `findMatches.ts` / `toolBodies.ts` coverage.
- `Transcript.tsx` `StatsPanel`: copy resume command branches on provider (`agy --conversation <id>` vs `claude --resume <id>`).

**Live tailing:** `FileWatcher` tails `transcript_full.jsonl` via byte-offset `parse_tail` (same `session-turns`, `session-tool-results`, `session-stats` events). When a `SYSTEM_MESSAGE` arrives for `sender=<cid>/task-<N>`, also emit a `ToolResultUpdate` backfilling step `N` from `.system_generated/steps/<N>/output.txt`. Title updates from `/rename` are picked up from `conversation_summaries.db` by the background poller.

## Arbitrary-step forking (`store/agy/fork.rs`)

When the user triggers **Fork from here** on a turn in an `agy` session (with `fork_uuid` mapping to step index `K`, snapped forward over any paired `GENERIC` tool-result steps so a call is never separated from its result):

1. **Subagent guard:** Query `SELECT 1 FROM steps WHERE idx <= ?1 AND (has_subtrajectory != 0 OR step_type IN (85, 127)) LIMIT 1` (`BROWSER_SUBAGENT = 85`, `INVOKE_SUBAGENT = 127`) and check `conversation_parents WHERE parent_id = ?1` in `conversation_summaries.db`. If matched, return a clear error matching native `agy`'s `fork.requireNoSubagents` constraint (and disable the Fork menu action with an explanatory tooltip on turns at or after a subagent invocation).
2. **Schema sanity check:** Verify expected tables (`trajectory_meta`, `steps`, `gen_metadata`, `executor_metadata`, `parent_references`, `trajectory_metadata_blob`) exist before mutating the clone; abort cleanly without leaving partial files if `agy` changed schema.
3. **WAL-safe DB clone:** Mint `new_cascade_id = Uuid::new_v4()` and `new_trajectory_id = Uuid::new_v4()`. Copy `conversations/<src>.db` to a temp path via `rusqlite::backup::Backup` (read-only on source).
4. **Rewrite identity & workspace:**
   - Update `trajectory_meta` with `new_trajectory_id` and `new_cascade_id`.
   - Rewrite `trajectory_metadata_blob` (`id = 'main'`) preserving unknown wire fields verbatim: update fields `2` (created_at), `3` (new meta UUID), `6` (`new_cascade_id`). If `target_cwd` differs from source `cwd` (cross-directory / worktree fork), also rewrite field `1` (`{1: file://<target_cwd>}`) and field `7` (`file://<target_cwd>`) — without this, `agy` silently executes tools in the original workspace.
5. **Truncate post-fork rows:**
   - `DELETE FROM steps WHERE idx > K`.
   - Drop `gen_metadata` rows where any varint in protobuf field `2` (`step_indices`) is `> K`.
   - Drop `executor_metadata` rows where protobuf field `3` (`last_step_idx`) is `> K`.
6. **Append fork lineage:** Insert into `parent_references` at `idx = COALESCE(MAX(idx), -1) + 1` with protobuf `{1: src_trajectory_id, 2: K, 3: src_trajectory_type, 4: step[K].step_type, 5: 2, 6: src_cascade_id}`.
7. **Finalize DB & clone `brain/`:** Run `PRAGMA wal_checkpoint(TRUNCATE)`, `chmod 0600`, atomically rename into `conversations/<new_cascade_id>.db`. Clone `brain/<src>/` to `brain/<new_cascade_id>/`, filtering `.system_generated/logs/transcript*.jsonl` to `step_index <= K`, copying only `.system_generated/steps/<N>` with `N <= K`, and skipping `.system_generated/messages/`.
8. **Custom title & tags:** If `custom_title` is provided, save it in `session-meta.json` `alias` (same as rename); source tags inherit via the existing `useSessionMeta` flow. No manual `conversation_summaries.db` write is required — `agy`'s next startup reconcile auto-indexes `conversations/<new_cascade_id>.db` into `conversation_summaries`, `conversations_fts`, and `jetbox_summaries_proto.pb`, and `claude-manager`'s own discovery reads `conversations/<new_cascade_id>.db` immediately.

## Permanent deletion (`store/agy/delete.rs`)

Two-step delete confirmation in the sidebar ⋯ menu, right-click menu, and multi-select bar behaves identically to Claude Code (closing any hosted terminal through the ⌘W dialog first when running). For `agy` sessions, deletion is permanent (no `.trash/` bundle):

1. **External liveness check:** Probe `presence/<id>.lock` via `presence::is_locked`. If locked by an external `agy` process, refuse with a clear error naming the open session rather than deleting out from under a live process.
2. **Delete per-session files:** Remove (ignoring `NotFound`) `conversations/<id>.db`, `-wal`, `-shm`, optional `conversations/<id>.pb`, `brain/<id>/`, `annotations/<id>.pbtxt`, and `presence/<id>.lock`.
3. **Delete SQLite index rows:** In one transaction on `conversation_summaries.db`, delete `<id>` from `conversation_summaries`, `conversations_fts`, and `conversation_parents` (`conversation_id = ?1 OR parent_id = ?1`).
4. **Strip resurrection caches:** Remove `<id>` from `jetbox_summaries_proto.pb` (strip repeated field `1` entries whose inner field `1` equals `<id>`, atomic temp + `chmod 0600` + rename), `cache/conversation_metadata.json`, `cache/last_conversations.json`, and matching lines in `history.jsonl`. Without stripping `jetbox_summaries_proto.pb`, `agy`'s next startup reconcile resurrects the deleted row in `conversation_summaries.db`.

## Embedded `agy` terminal, `+ New` binding & live status

### Binary discovery, argv & theme

- `find_agy()` mirrors `find_claude()` (`login_path()` → `interactive_path()` → fallback dirs including `/opt/homebrew/bin`, `~/.local/bin`, `/usr/local/bin`), with optional explicit override from Settings (`sessions.agy.binaryPath`). No `claude-tracked` wrapper.
- **Launch argv:**
  - Resume: `agy --conversation <uuid> --log-file <tmp>/ccm-agy-<nonce>.log` plus configured flags (`--dangerously-skip-permissions` when enabled, `--mode <auto|accept-edits|plan>` when not `default`, `--sandbox` when enabled).
  - Fresh (`+ New`): same flags without `--conversation`.
- **Theme & keyboard:** `agy` queries `OSC 11;?` at startup, answered natively by `@xterm/xterm` v6; default 16-color ANSI scheme follows `terminalTheme.ts` live across Dark/Light switches. `Shift+Enter` (`\x1b\r`) already inserts a newline without submitting.

### `+ New` UUID binding & immutable `ptyKey`

`agy` has no `--session-id` flag and mints no UUID until the user submits the first prompt (~109 ms after Enter). Because we do not handle in-PTY `/new`, `/fork`, or `/resume`, binding is a one-shot transition:

```mermaid
stateDiagram-v2
    [*] --> Pending : "+ New (Agy) → ptyKey, sessionId = pending:<nonce>"
    Pending --> Bound : "log tail sees Streaming conversation <uuid>"
    Pending --> Exited : "process exits before first prompt"
    Bound --> Exited : "process exits or tab closed"
```

- **Zero I/O race on bind:** `TerminalState` keys PTY handles and all PTY IPC (`terminal_input`, `terminal_resize`, `terminal_close`, `terminal-output`, `terminal-exit`) by an immutable **`ptyKey`** minted at spawn. A separate mutable `session_to_pty: HashMap<String, String>` index serves `owner()`, `hosted()`, `rekey(pending_id, real_uuid)`, and `terminal-released`.
- **Frontend stability:** `<TerminalView>` is keyed by `ptyKey` so `pending:<nonce> → <real-uuid>` never unmounts or clears the live `xterm.js` canvas. `TerminalPane.tsx` mounts when `sessionId && (filePath || cwd)` (removing the falsy-`filePath` block on pending `agy` tabs). When `terminal-session-bound` fires (`{ ptyKey, oldId, newId, filePath }`), `App.tsx` updates `target`, `lastTab`, `lastViewed`, and migrates any tags inherited onto `pending:<nonce>` in `useSessionMeta` over to `newId`.
- **One-shot log watcher:** Only spawned for fresh (`pending:*`) `agy` PTYs; tails `--log-file` until the first `Streaming conversation ([0-9a-f-]{36})` line arrives, re-keys `session_to_pty`, emits `terminal-session-bound`, and stops watching (cleanup deletes the temp log file on PTY exit).

### Live status (`session::status` integration)

`SessionState` / `step()` / `verdict()` in `crates/core/src/session/status.rs` needs **zero structural changes**:

- **Hosted `agy` terminals:** `agy 1.5.15` natively speaks `OSC 7501` wire-compatible with `program_status.rs` (`PROBE_REPLY = b"\x1b]7501;?\x07"`), reporting `working`, `blocked:kind=auth|permission|question`, `done`, and `idle` (including immediately on Esc interrupt). Idle TUI repaints are `0 B/s`, so `BUSY_MIN_BYTES = 256` also holds cleanly as fallback.
- **Unhosted `agy` sessions (`scan_activity`):** Combine one query on `conversation_summaries.db` (`status`, `not_fully_idle`, `last_modified_time`) with lock-free `presence::is_locked`:
  - Lock not held (`F_UNLCK`): session is not running (instantly eliminates stale `CASCADE_RUN_STATUS_RUNNING` ghosts left by an external `SIGKILL`, without waiting 180 s); `FileTurn::User` dated from `last_modified_time`.
  - Lock held (`F_WRLCK`) + `DB = RUNNING`: inspect trailing step of `transcript_full.jsonl` — if it is `PLANNER_RESPONSE` calling `ask_question` with no result, treat as `Line::Question` (`awaiting_input = true`); otherwise `Line::Continues` (running).
  - Lock held (`F_WRLCK`) + `DB = IDLE`: if `transcript_full.jsonl` ends on `PLANNER_RESPONSE` with unanswered `tool_calls`, treat as permission-parked (`awaiting_input = true`); otherwise `Line::Reply`.
- **External concurrency warning:** Because `presence/<uuid>.lock` is advisory only, `terminal_open` checks `presence::is_locked` before spawning an unhosted `agy` session and warns if an external `agy` already holds it.
- **Parallel graceful teardown:** In `terminal.rs`, `close_window()` and `close_all()` send `SIGTERM` to all affected `agy` `-pgid`s in parallel first, wait up to one shared 3 s grace window (keeping reader threads draining master fds to avoid macOS `?Es` `ttywait`), and escalate to `SIGKILL` only for stragglers. Verified to exit `0` in ~2.2 s with `0` orphans and cleanly reset DB `status` to `IDLE`.

## UI details (1A · 2B · 3C · 4A)

- **1A — Sidebar row badge (`Sidebar.tsx`):** Render a 12 px monochrome provider icon directly before `s.project_label` on every row (`title="Claude Code"` / `title="Antigravity CLI"`). Always visible (no auto-hide). Update running-dot tooltip and `OpenSessionsPane` / `ConfirmStopDialog` / `TerminalView` loading copy to be provider-aware (`"Antigravity is working…"` / `"Starting agy…"`).
- **2B — Provider filter (`SessionFilters.tsx` + `GlobalFind.tsx`):** Add a compact icon trigger next to the Clock icon in `SessionFilters` (always visible, no auto-hide). Opens a `FilterMenu` with `All providers`, `Claude Code`, and `Antigravity (agy)`. Active filter tints the trigger border/icon in `--color-accent`, shows the provider's glyph, and clears with the existing single `✕` button. Global Find adds `provider:` operator (`provider:claude`, `provider:agy`) to `searchQuery.ts`, `searchOptions.ts`, and `GlobalFind.tsx`.
- **3C — Split `+ New` button (`Sidebar.tsx`):** Replace the single `+ New` button with a compact split button (`+ Claude` or `+ Agy`, remembering the last-used provider in `config.ui.defaultNewProvider`, plus a `▾` half). Clicking the main half opens the existing `+ New` popover targeting that provider (`New Agy in …` / `New Claude in …`). Clicking `▾` opens a small two-item menu (`New Claude session…` / `New Agy session…`) that switches the remembered provider and opens the popover.
- **4A — Settings → Sessions (`Settings.tsx` + `config.rs`):** Keep one `Sessions` section with two sub-headers:
  - `Claude Code`: existing *Skip even protected permission prompts* checkbox.
  - `Antigravity (agy)`: *Execution mode* dropdown (`default`, `auto`, `accept-edits`, `plan`), *Auto-approve tool permissions* checkbox (`--dangerously-skip-permissions`, default `true` to match Claude's bypass default), *Terminal sandbox* checkbox (`--sandbox`, default `false`), and *Binary override* text input (empty = auto-discover `agy`).
- **Status file (`status_file.rs`):** Add optional `"provider": "claude" | "agy"` to each `SessionStatus` entry while keeping `version: 1` backwards-compatible.
- **`ccm session` CLI (`crates/cli`):** Resolve session IDs/prefixes across both `Roots.claude` and `Roots.agy` (add `--agy-root` alongside `--root`), and extend `reader::{files, commands, prompts}` for `agy` tool names.

## Known gaps & risks

### Minor unavoidable `agy` gaps
1. **No `!cmd` Bash turns:** `agy`'s `!` shell mode is TUI-only and never written to DB or JSONL.
2. **No `bashEditDiff` on `run_command`:** Only `edit_file`/`write_file` (and legacy equivalents) emit rich diffs.
3. **`cache_creation_tokens = 0`:** Not reported separately by `agy`.
4. **No in-conversation rewound branches:** `agy` steps are strictly linear (`idx` PK).
5. **No fork past subagent invocations:** Guarded to match native `agy`'s `fork.requireNoSubagents`.

### Main technical risk
- **Undocumented internal protobuf wire fields:** Forking, `jetbox_summaries_proto.pb` stripping, and DB `call_id` matching rely on internal `agy 1.5.15` protobuf field numbers because `agy` exposes no public fork/delete CLI or ACP RPC. Mitigated by preserving unknown wire fields verbatim, keeping `step_index`-offset tool pairing as fallback, checking table schema before fork/delete mutations, and keeping a live smoke test in the verification suite.

## Implementation phases & verification

1. **Phase 1 — Core `Provider`, discovery, hybrid transcript reader & `ccm session`:** `Provider` + `Roots`, `rusqlite` + `proto.rs` + `presence.rs`, `store/agy/{discover,transcript}.rs`, `GlobalFind` + `message_previews`, `ccm session` cross-root resolution, and full Rust unit tests over synthetic SQLite + JSONL fixtures.
2. **Phase 2 — Fork & permanent delete:** `store/agy/{fork,delete}.rs` (SQLite Backup API, cross-cwd rewrite, fork-of-a-fork `ORDER BY idx DESC LIMIT 1`, subagent guard, `jetbox_summaries_proto.pb` + `cache/*.json` strip, `F_GETLK` guard) + unit tests checking SQLite/FTS5 integrity and resurrection immunity.
3. **Phase 3 — Embedded `agy` terminal & live status:** `ptyKey` split in `terminal.rs` / `TerminalPane.tsx`, `find_agy()`, `--log-file` one-shot `pending:<nonce> → <uuid>` binding, `OSC 7501` passthrough, unhosted `F_GETLK` + `ask_question`/permission status, parallel `SIGTERM` teardown, and `Settings` config wiring.
4. **Phase 4 — UI parity (`1A`, `2B`, `3C`, `4A`) & rich tool cards:** Sidebar row glyphs, `SessionFilters` provider icon menu, split `+ New ▾` button, Settings two-sub-block `Sessions` panel, `GlobalFind` `provider:` operator, and `agy` tool adapters (`edit_file`/`write_file`, `run_command`, `ask_question`, `invoke_subagent`, `send_message`, `run_workflow`).
5. **Phase 5 — Sandbox isolation & proofs:** Isolate `CCM_AGY_ROOT` in `scripts/agent-app.sh`, `scripts/prove` (defaulting to an empty dir so existing Claude proofs never see real `~/.gemini/antigravity-cli` sessions), and `scripts/guided.sh`; add `scripts/proofs/agy-parity.sh` exercising sidebar (`1A`/`2B`/`3C`), Settings (`4A`), rich transcript rendering, fork lineage/mark lane, global find, and deletion in the hidden agent copy.
