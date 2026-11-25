# Antigravity CLI (`agy`) support — design

*   **Author:** zillydev
*   **Status:** Proposed
*   **Date:** 2026-11-24

--------------------------------------------------------------------------------

## Overview

Add first-class support for Antigravity CLI (`agy`) sessions stored under `~/.gemini/antigravity-cli` alongside Claude Code sessions, with full Manager parity: browsing, live status dots, hybrid transcript rendering, rich tool cards and diffs, live tailing, in-session and global search, bookmarks, tags/aliases/notes, arbitrary-step forking with lineage and mark ticks, permanent locked-safe deletion, multi-window hosting, `ccm session` CLI commands, and an embedded `agy` terminal tab.

Desktop Antigravity App sessions (`~/.gemini/antigravity`) are out of scope. Every feature works identically across both providers except the embedded terminal itself (`agy` TUI vs `claude` TUI) and a short list of platform facts `agy` does not persist (`!` bash mode, `bashEditDiff`, `cache_creation_tokens`, and rewound branches). A fork past a subagent's start keeps that subagent's work as history but detaches it (see Arbitrary-step forking).

Delivery is split into **four independently mergeable increments** (`1A → 1B → 2 → 3`) to keep blast radius low, separate core/CLI changes from frontend UI, and isolate reverse-engineered write/log paths from the read-only core: (1A) `crates/core` Agy store/reader/status/search, `ccm session` CLI, and sandbox/fixture harness; (1B) read-only Tauri/React UI (`1A`/`2B`, provider glyphs, tool adapters, and read-only `agy-parity.sh`); (2) embedded `agy` terminal, `ptyKey`/`pending:<nonce>` binding, `3C`/`4A` UI, live tailing, and graceful teardown; and (3) Agy arbitrary-step forking and permanent deletion.

Basis: empirically verified 2026-11-24 against `agy` 1.5.15 (`~/.gemini/antigravity-cli`) across live multi-turn, parallel-tool, background-task, interrupt, compaction, subagent, fork, delete, macOS `flock`/`fcntl(F_GETLK)`, SQLite WAL read-only, `HOME` isolation, protobuf/step-blob layout, and PTY `SIGTERM` (~2.2 s clean exit, 0 orphans, DB `status` reset to `IDLE`) experiments, audited against the `claude-manager` workspace.

## Product decisions

| Area | Decision |
| --- | --- |
| **Session scope** | `agy` CLI (`~/.gemini/antigravity-cli`) only; Desktop App summaries imported into `conversation_summaries.db` (`app_data_dir = 'antigravity'`) and subagent conversations (`parent_conversation_id != ''` or `nesting_depth > 0`) are excluded. |
| **Row & view indicators (1A)** | Monochrome provider glyph (`ProviderIcon`, 12 px, `currentColor`, tooltip `Claude Code` / `Antigravity CLI`) directly before the project name on every sidebar row, plus matching glyphs in `OpenSessionsPane`, `BookmarkBrowser`, `GlobalFind` session headers, `LineageTree`, `SessionHeading`, and `ConfirmStopDialog`. Always shown, even when only one provider has sessions. |
| **Provider filter (2B)** | Compact icon button beside the Clock icon in `SessionFilters` (`All providers` / `Claude Code` / `Antigravity (agy)` via the same `Dropdown` + `FilterMenu`, accented when filtered, cleared by the single `✕`). Always shown; `Tags` keeps its full text label (`Tags` / `Tags · N`), allowing the filter bar to wrap cleanly into two balanced rows only when all filters + Zed + `✕` are active simultaneously at 320 px. When filtered to a single provider, the `Project` dropdown narrows to that provider's projects (keeping any currently selected project pinned). Global Find adds `provider:claude` / `provider:agy` with autocomplete, chip display, and `isRunnable` support. |
| **`+ New` flow (3C)** | Compact split button (`+ Claude ▾` / `+ Agy ▾`) in the sidebar filter bar, remembering the last-used provider in `config.ui.defaultNewProvider` (default `"claude"`). Clicking the main half opens the `+ New` popover for that provider; clicking `▾` picks `New Claude session…` or `New Agy session…` (showing a dim `(not found)` hint and an inline `Settings…` link inside the popover if `agy` is not installed). |
| **Settings → Sessions (4A)** | One `Sessions` section with two sub-headers: `Claude Code` (existing *Skip even protected permission prompts*) and `Antigravity (agy)` (*Execution mode*: `Default` / `Auto` / `Accept edits` / `Plan`; *Auto-approve tool permissions* `--dangerously-skip-permissions`, default `true`; *Terminal sandbox* `--sandbox`, default `false`; *Binary override* committed on blur/Enter with `~/` expansion and live validation). |
| **In-PTY session switches** | Out of scope — we do not track or rebind `/new`, `/fork`, or `/resume` typed inside an already-resumed/bound embedded `agy` terminal. Only the initial `pending:<nonce> → <uuid>` bind on `+ New` is handled (with conflict recovery actions if `/resume <already-hosted-uuid>` is run in a pending tab, and non-destructive metadata merge if `/resume <existing-unhosted-uuid>` is run). |
| **Fork naming** | `fork_session` in `crates/core` never touches `session-meta.json`; `session-meta.json` stays single-writer through the frontend (`useSessionMeta`). Forks inherit source tags in the frontend and never inherit the parent's `/rename` annotation. `commands::fork_session` rejects a non-`None` `custom_title` for Agy rather than silently dropping it. |
| **Deletion** | Permanent deletion for `agy` sessions (no `.trash/` bundle), guarded by lock-free `F_GETLK` against deleting an open session and unmistakably distinguished in two-step confirmation copy (`Confirm permanent delete`, `Delete N (K permanent)` for mixed selections, and permanent-delete wording in `ConfirmStopDialog` derived from `deletePrompt.all`, not just `deletePrompt.working`). Always performs best-effort atomic-temp cleanup of global Agy caches (self-healing on `agy` startup reconcile since `conversations/*.db` is the source of truth) and never touches `history.jsonl`. |
| **Guided & agent isolation** | `guided.sh` isolates `CCM_AGY_ROOT` for transcript, sidebar, fork, and delete inspection via `guided.sh copy <agy-id>`. In `Mode::Agent` (`CM_AGENT=1`), `CM_GUIDED=1`, or sandboxed `CCM_AGY_ROOT`, `terminal_open` refuses spawning live `agy` PTYs unless `CCM_AGY_HOME` is explicitly set to a non-real home, preventing silent writes into real `~/.gemini/antigravity-cli`. Live `agy` PTY manual verification in Increment 2 uses plain `make dev`. |

## On-disk format & strict CLI filtering

`agy` resolves `~/.gemini/antigravity-cli` (and `~/.gemini/config`) strictly from `HOME` (root `agy` rejects `--gemini-dir` and ignores `ANTIGRAVITY_*` env vars, and OAuth state is also isolated per `HOME`). For `claude-manager` discovery, CLI reading, and test/proof isolation, `CCM_AGY_ROOT` overrides the default `~/.gemini/antigravity-cli`.

Per-session and root files under `<agy_root>`:

```text
<agy_root>/
├── conversation_summaries.db           # SQLite WAL: conversation_summaries, conversations_fts (FTS5), conversation_parents
├── jetbox_summaries_proto.pb           # Protobuf repeated field 1 (wt=2) map {1: uuid, 2: CascadeTrajectorySummary}
├── cache/conversation_metadata.json    # Keyed by conversations.<uuid>
├── cache/last_conversations.json       # Workspace-path -> last conversation UUID map for `agy -c`
├── conversations/<uuid>.db (+-wal/-shm)# Canonical store: plain unencrypted protobuf blobs, zero DB checksums/signatures
├── annotations/<uuid>.pbtxt            # Optional textproto title annotation (`title:"..."`)
├── presence/<uuid>.lock                # Advisory BSD flock(LOCK_EX) file (0 bytes)
└── brain/<uuid>/
    ├── .user_uploaded/                 # User-pasted/attached images
    └── .system_generated/
        ├── logs/
        │   ├── transcript_full.jsonl   # Lossless per-step JSONL export (flushed atomically per \n)
        │   ├── transcript.jsonl        # Compact JSONL export
        │   ├── chunks/                 # Chunked transcript logs (skipped on fork)
        │   └── media/                  # Tool-returned media (e.g. read_file on PNG)
        ├── steps/<step_index>/output.txt # Untruncated step output (including completed background run_command)
        ├── subagents/<sub-uuid>.json   # Subagent manifest ({conversationId, subagentDescriptor, spawnStepIndex})
        └── messages/<msg-uuid>.json    # Optional structured async message metadata
```

Verified schema and format invariants on `agy 1.5.15`:

- **`conversations/<uuid>.db` tables:** `trajectory_meta(trajectory_id PK, cascade_id, trajectory_type, source)`, `steps(idx PK, step_type, status, has_subtrajectory, metadata, error_details, permissions, task_details, render_info, step_payload, step_format)`, `gen_metadata(idx PK, data, size)`, `executor_metadata(idx PK, data)`, `parent_references(idx PK, data)`, `trajectory_metadata_blob(id PK DEFAULT "main", data)`, and optional `battle_mode_infos(idx PK, data)`.
- **Protobuf wire layouts:**
  - `trajectory_metadata_blob` (`id = 'main'`): field `1` (wt=2, repeated `WorkspaceMetadata` message with inner fields `1: workspace_uri`, `2: git_root_uri`, `3: git_repo_proto`, `4: git_branch`), field `2` (wt=2, `created_at` Timestamp), field `3` (wt=2, meta UUID), field `6` (wt=2, `cascade_id`), field `7` (wt=2, `file://...` workspace URI), plus unknown fields (`15`, `18`, etc.) preserved verbatim.
  - `gen_metadata.data`: field `2` (`step_indices`) is encoded as **packed varints (wire type 2)** covering a turn's steps (e.g. `[1..=6]`; decoder accepts both packed wt=2 and unpacked wt=0).
  - `executor_metadata.data`: a single row can span the entire conversation (`idx = 0`, field `3` `last_step_idx = 49` on a 50-step session). Forking MUST clamp field `3` to `K` rather than deleting spanning rows.
  - `parent_references.data`: `{1: src_trajectory_id (wt=2), 2: fork_step_idx (wt=0), 3: src_trajectory_type (wt=0), 4: step_type (wt=0), 5: ref_type (wt=0, 2 = FORK), 6: src_cascade_id (wt=2)}`.
  - `steps.step_payload` (along with `task_details`, `render_info`, and `error_details`) & `transcript_full.jsonl` embed absolute `brain/<uuid>...` paths for externalized outputs, scratch files, and media (verified 24 hits in a 50-step `transcript_full.jsonl` and matching hits in `steps.step_payload`, distinct from the `steps.metadata` provenance header). Because UUIDs are fixed 36 ASCII bytes and `step_format == 0` stores raw protobuf bytes, rewriting the literal `brain/<src_uuid>` substring (followed by `/` or a non-hex boundary) to `brain/<new_uuid>` on fork preserves protobuf wire lengths verbatim without touching step provenance IDs.
- **`conversation_summaries.db` quirks:**
  - Timestamps (`last_modified_time`, `last_user_input_time`) use a **space separator** (`2026-11-24 10:30:35.121913+00:00`), not ISO-8601 `T`.
  - 0-step sessions store Go zero-time (`0001-01-01 00:00:00+00:00`) in both timestamp columns; any parsed timestamp with `year <= 1` MUST map to `None` (never negative epoch or `1970-01-01`).
  - `workspace_uris` is a JSON array string (`["file:///..."]`).
  - Includes a `killed` numeric (`0`/`1`) column alongside `status` and `not_fully_idle`.
- **Strict CLI filter invariant:** `agy`'s `ServerBackend.fallbackConvImportDirs` copies Desktop App summaries into `conversation_summaries.db` with `app_data_dir = 'antigravity'`, `raw_summary = NULL`, and no local `conversations/<uuid>.db`. Discovery MUST start from local `conversations/<uuid>.db` files on disk (left-joining `conversation_summaries.db`), skip any UUID whose summary row marks `app_data_dir` non-empty and `!= 'antigravity-cli'` or `parent_conversation_id != ''` or `nesting_depth > 0`, and also skip any UUID a session's `brain/<uuid>/.system_generated/subagents/<child>.json` manifest names, which marks a brand-new subagent before `conversation_summaries.db` flushes (its own `.db` carries no parent link in 1.5.16; a non-fork `parent_references` row, where one exists, excludes it too).
- **Subagent lifecycle (verified 2026-11-25 on `agy` 1.5.16):**
  - *Start:* the parent's planner calls `invoke_subagent {Prompt, Role, TypeName}` (`TypeName: "self"` clones the parent's setup). `agy` creates a separate conversation `conversations/<child>.db` + `brain/<child>/`, answers the call with a plain `GENERIC (132)` step (`Created the following subagent: {conversationId, logAbsoluteUri, workspaceUris}` … `no need to poll`; no `INVOKE_SUBAGENT` step type, `has_subtrajectory = 0`), writes the manifest `{conversationId, subagentDescriptor: {typeName, role}, state: "SUBAGENT_STATE_ALIVE", spawnStepIndex, workspaceUris}` into the parent's `brain/`, and a summary row with `parent_conversation_id`, `nesting_depth = 1`, `agent_name = typeName`. The child's `.db` has no `parent_references` row. The start does not block: the parent's turn ends.
  - *Run:* the child's task arrives as its step 0, a `SYSTEM_MESSAGE` `[Message] … sender=<parent> … content=<Prompt>`; it then runs its own tools and model like any conversation.
  - *Report:* the child calls `send_message {Recipient: <parent>, Message}`. `agy` writes `brain/<parent>/.system_generated/messages/<msg-id>.json` (`sender`, `recipient`, `priority`, `content`, `renderDetails.messageTitle`, `sourceMetadata.tool` naming the child's call), marks it in `messages/read.json`, and appends a `SYSTEM_MESSAGE` step `[Message] … sender=<child> … content=<Message>` to the parent, which starts a new parent turn without user input. The manifest's `state` stays `SUBAGENT_STATE_ALIVE` after the child finishes.
- **Canonical `SessionSummary.file_path`:** Always `<agy_root>/conversations/<uuid>.db` (never `transcript_full.jsonl`). It exists even for 0-step sessions, lets every `file_path`-taking Tauri command and `ccm session <path>` identify `Provider::Agy` unambiguously, and deterministically derives `brain/<uuid>/`, `presence/<uuid>.lock`, and `annotations/<uuid>.pbtxt` via `paths::agy_root_from_db()` (which strictly requires `parent.file_name() == Some("conversations")`, returning `None` for arbitrary `.db` files like `/tmp/copied.db`).

## Architecture

### Core `Provider`, `Roots` & Cargo dependencies (`crates/core`)

Add `Provider` in `crates/core/src/store/mod.rs` (re-exported):

```rust
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Claude,
    Agy,
}

impl Provider {
    /// Classify a non-empty session file path. Recognizes `<agy>/conversations/<uuid>.db`
    /// and `<agy>/brain/<uuid>/.system_generated/logs/transcript*.jsonl` as `Agy`,
    /// returning `None` for empty paths (e.g. unbound `pending:*` sessions).
    pub fn try_from_path(path: &Path) -> Option<Self> {
        if path.as_os_str().is_empty() {
            return None;
        }
        if path.extension().and_then(|e| e.to_str()) == Some("db")
            || paths::agy_db_from_transcript(path).is_some()
        {
            Some(Self::Agy)
        } else {
            Some(Self::Claude)
        }
    }
    pub fn from_path(path: &Path) -> Self {
        Self::try_from_path(path).unwrap_or(Self::Claude)
    }
    pub fn as_str(self) -> &'static str {
        match self { Self::Claude => "claude", Self::Agy => "agy" }
    }
}
```

- `paths::agy_root_from_db(db_path: &Path) -> Option<PathBuf>` strictly verifies `db_path.parent()?.file_name() == Some(OsStr::new("conversations"))` before returning `db_path.parent()?.parent()`.
- `paths::agy_db_from_transcript(path: &Path) -> Option<PathBuf>` recognizes `.../<agy_root>/brain/<uuid>/.system_generated/logs/transcript[_full].jsonl` and maps it to `<agy_root>/conversations/<uuid>.db`, so `ccm session <path-to-transcript_full.jsonl>` resolves cleanly as `Provider::Agy` instead of failing as Claude JSONL.
- Code handling unbound `pending:*` sessions (where `file_path` is `""`) always uses the explicit `provider: Provider` field or `Provider::try_from_path`, never passing `""` into `Provider::from_path`.

Add `#[serde(default)] pub provider: Provider` to `SessionSummary`, `RenderedSession`, `CommitResult`, `SessionStatus` (`status_file.rs`), and `PendingSession` (`activity.rs`).

Add `Roots` and Agy path helpers in `crates/core/src/store/paths.rs`:

```rust
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roots {
    pub claude: Option<PathBuf>,
    pub agy: Option<PathBuf>,
}
```

- `default_claude_root()`: non-empty `$CLAUDE_CONFIG_DIR`, else `~/.claude`.
- `default_agy_root()`: non-empty `$CCM_AGY_ROOT`, else `~/.gemini/antigravity-cli`. Tests and proofs isolate by setting `CCM_AGY_ROOT` to a dedicated empty directory (never `""`, which falls back to `HOME`).
- **Missing-root resilience:** `store::discover(&Roots)` errors only when `roots.is_empty()` or when the sole readable root fails with a non-`NotFound` error. `ErrorKind::NotFound` on `<claude>/projects` or `<agy>/conversations` yields 0 sessions and 0 warnings, so both Claude-only and Agy-only users (and single-provider sandboxes) work cleanly with zero cost for the absent provider.
- Update `Shared` (`crates/app/src/shared.rs`), `commands.rs` (`list_sessions`, `tool_names`, `refresh_sessions`), `lib.rs` poller, and `crates/cli/src/lib.rs` to operate on `&Roots`. Update `commands::delete_session` and `commands::fork_session` to dispatch strictly on `Provider::try_from_path(&file_path)` (deriving `<agy_root>` via `paths::agy_root_from_db(&path)`, bailing cleanly if `None`, and never calling `default_claude_root()` for Agy paths).

Split `crates/core/src/store/` into `store/claude.rs` (existing logic) and `store/agy/`:

| Module | Responsibility |
| --- | --- |
| `store/agy/proto.rs` | ~180-line zero-dependency protobuf wire-format decoder/encoder supporting varints (wt=0), fixed64 (wt=1), length-delimited (wt=2), fixed32 (wt=5), packed and unpacked repeated varints, RFC 3986 `file://` URI percent-encode/decode, and verbatim unknown-field passthrough. |
| `store/agy/presence.rs` | Lock-free `is_locked(path) -> bool` on Unix via `libc::fcntl(O_RDONLY, F_GETLK, F_WRLCK)` on `presence/<uuid>.lock` (verified on macOS XNU: returns `F_WRLCK` with `l_pid = -1` while a live `agy` holds `flock(LOCK_EX)` and `F_UNLCK` immediately on exit or `SIGKILL`, without ever acquiring a lock); `#[cfg(not(unix))]` stub returning `false`. |
| `store/agy/discover.rs` | Left-join discovery from `conversations/*.db`, WAL-aware `mtime`, cached `dir_signature` and cached `scan_activity` avoiding 3 s WAL thrash, `.db`-only fallback for brand-new/forked sessions, and `read_cwd()`. |
| `store/agy/transcript.rs` | Hybrid reader (`transcript_full.jsonl` + read-only `conversations/<uuid>.db`), deterministic `UUIDv5` step addressing, `RenderedSession` / `AgyTailState` live-tail projection, `open_for_reader`, `search_messages`, `message_previews`, and `message_snippets`. |
| `store/agy/fork.rs` | Upfront `presence::is_locked` guard, arbitrary-step fork of a copy of the at-rest `.db` + `-wal`, schema + `step_format == 0` verification, subagents detached under fresh ids, `brain/<src_uuid>` path rewrite across step blobs + `transcript*.jsonl`, `gen_metadata` trimming + `executor_metadata` clamping, `parent_references` append, denylist `brain/` copy, and atomic `brain/`-before-`.db` finalization. |
| `store/agy/delete.rs` | Lock-guarded permanent deletion of per-session files plus unconditional best-effort atomic-temp cleanup of `conversation_summaries.db`, `jetbox_summaries_proto.pb`, and `cache/*.json` (never touching `history.jsonl`). |

**Cargo dependencies:**
- `crates/core/Cargo.toml`:
  - `uuid = { version = "1", features = ["serde", "v4", "v5"] }` (adds `v5`).
  - `rusqlite = { version = "0.32", features = ["bundled"] }` (`bundled` compiles SQLite with `-DSQLITE_ENABLE_FTS5` enabled by default, covering `conversations_fts` deletes).
  - `[target.'cfg(unix)'.dependencies] libc = "0.2"` (for `presence.rs`).
- Workspace `Cargo.toml`: `[profile.dev.package.libsqlite3-sys]` and `[profile.dev.package.rusqlite]` with `opt-level = 3` (small one-time cold compile cost, cached across incremental builds, keeping `make dev` SQLite reads and backups fast).
- **Read-only SQLite WAL helper (`open_agy_db_ro`):** Open with `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX`, `PRAGMA busy_timeout = 2000`, `PRAGMA query_only = ON`. Verified on macOS SQLite across cleanly closed DBs, active WAL writers, and dirty `-wal` without `-shm` (including `0555` read-only dirs). If bundled SQLite ever returns `SQLITE_READONLY_RECOVERY` (extended code `264`) on a dirty uncheckpointed WAL, never mutate `agy`'s live DB: log a warning and fall back to JSONL-only parsing (`step_index`-offset pairing) plus `immutable=1` static metadata (`trajectory_metadata_blob` / `parent_references`).

### Discovery, WAL-aware `mtime` & `dir_signature` (`store/agy/discover.rs`)

Discovery starts from `conversations/*.db` and **left-joins** `conversation_summaries.db` (so newly forked and 0-step sessions appear immediately before `agy` reconciles them):

1. Walk `<agy_root>/conversations/`: keep files with `extension() == Some("db")` whose stem parses as `Uuid` (ignoring `-wal`, `-shm`, `.pb`, `.tmp`).
2. **WAL-aware `mtime`:** Compute `wal_aware_mtime(agy_root, id, db_path) -> (SystemTime, u64, u64)` as `max(db_mtime, wal_mtime, transcript_mtime)` (constructing `-wal` by pushing `"-wal"` onto `OsString`, never `with_extension`) plus `(wal_len, transcript_len)` for sub-second cache invalidation. Storing this in `SessionSummary.mtime` ensures `GlobalFind`'s `after:` prefilter (`GlobalFind.tsx:147`) and sort-by-updated never drop active WAL sessions.
3. **Optional bulk summary query:** Read `conversation_summaries.db` (if present) into `summaries: HashMap<Uuid, SummaryRow>` (`app_data_dir == "antigravity-cli" && parent_conversation_id == "" && nesting_depth == 0`) and `excluded: HashSet<Uuid>` (non-empty `app_data_dir != "antigravity-cli"`, or `parent_conversation_id != ""`, or `nesting_depth > 0`). Parse space-separated timestamps (`parse_agy_timestamp`, returning `None` for Go zero-time `year <= 1`) and `killed: bool`. Any open/query failure records a warning and proceeds with `.db`-only resolution.
4. **Per-session mtime-keyed cache (`OnceLock<Mutex<HashMap<PathBuf, Arc<CachedAgySession>>>>`):**
   - Skip `excluded` IDs with zero `.db` opens.
   - Cache key: `(wal_mtime, wal_len, transcript_len, summary_title, annotations_mtime)`.
   - **Pure-transcript invariant (no live-process state in cache):** `CachedAgySession` stores ONLY facts derived purely from the transcript/DB/title/annotations — NEVER `presence.lock` or `conversation_summaries.status` — so `awaiting_input` is never poisoned by transient external process state.
   - On cache miss, open `<id>.db` read-only (+ `transcript_full.jsonl` if present):
     - `.db`-only subagent check via `parent_references` (exclude non-fork parent refs); the spawner's manifests (above) cover a 1.5.16 child, whose `.db` has none.
     - `cwd` & `git_branch` from `trajectory_metadata_blob` (`id = 'main'`) field `1.1` (fallback field `7`, fallback first URI of `summary_row.workspace_uris` JSON array), stripping `file://` and percent-decoding; `git_branch` from field `1.4` (skipping `""` and `"HEAD"`); `project_label = paths::label_from_cwd(&cwd)` (fallback `"(unknown)"`).
     - Title precedence: non-empty `summary_row.title` → `annotations/<id>.pbtxt` (`title:"..."` textproto unescaped) → latest typed user prompt → `"(untitled)"` (60-char truncated).
     - `total_tokens`: last non-`CHECKPOINT` `PLANNER_RESPONSE` step's `input_tokens.saturating_add(cache_read_tokens)`.
     - `last_event_at` & `awaiting_input`: pure function of the last real conversation step (never `conversation_summaries.last_modified_time`, so `/rename` never looks like activity).
     - `tools`: count all normalized (prefix-stripped) `tool_calls[].name` across `PLANNER_RESPONSE` steps; `store::discover(&roots)` aggregates `tool_counts` across both `claude` and `agy`.
5. **WAL-safe `dir_signature(&Roots) -> u64` (zero 3 s thrash):**
   - Feed `(path, db_mtime, db_len, wal_mtime, wal_len, transcript_mtime, transcript_len)` directly into `DefaultHasher` over `conversations/*.db` (no XOR bit-twiddling) and `(path, mtime)` over `annotations/*.pbtxt`.
   - Never hash raw `conversation_summaries.db` / `-wal` mtimes directly (Desktop App imports and `RUNNING`/`IDLE` transitions churn them every few seconds). Instead, cache `(max(summaries_db_mtime, summaries_wal_mtime), titles_hash)` in a `Mutex`: when the combined mtime is unchanged, reuse `titles_hash` (zero SQLite opens); when either `.db` (e.g. WAL checkpoint) or `-wal` advances, run one ~0.2 ms `SELECT conversation_id, title FROM conversation_summaries WHERE app_data_dir = 'antigravity-cli'` to hash `(id, title)` pairs. Status-only churn hashes identically; `/rename` triggers re-discovery immediately.

### Deterministic step IDs & lineage invariants

`agy` steps are indexed by sequential integer `step_index` (`steps.idx`), not per-message UUIDs. To integrate cleanly with `Uuid`-typed bookmarks, search jumps, fork cutoffs, Mark Lane ticks, Lineage Tree, and `ccm session`, mint deterministic IDs:

- `agy_step_uuid(cid: Uuid, step_index: u64) -> Uuid = Uuid::new_v5(&AGY_STEP_NS, format!("{cid}:{step_index}"))`.
- Including `cid` ensures step IDs never collide across sessions in `LineageTree.tsx`'s snippet map.
- **Fork lineage invariant:** Native `/fork` and our external fork both append rows to `parent_references(idx, data)` (`idx = 0` grandparent, `idx = 1` direct parent). Discovery reads `SELECT data FROM parent_references ORDER BY idx DESC` and picks the first row where field `5 == 2` (`FORK`). For a fork `B` cut from parent `A` at step `K`:
  - `B.forked_from = Some(A)` (field `6`: `parent_cascade_id`)
  - `B.forked_from_message = Some(agy_step_uuid(A, K))` (uses parent `A`'s `cid`, matching `A`'s turn `uuids` for Mark Lane ticks and Lineage Tree jumps)
  - `B.fork_boundary = Some(agy_step_uuid(B, K))` (uses child `B`'s `cid`, matching `B`'s turn `uuids` for `ForkOrigin`)
  - `B.fork_label`: first typed non-`/` `USER_INPUT` prompt at `step_index > K` (60-char truncated), else `None`.

## Hybrid transcript rendering, live tail, search & `ccm session`

### Hybrid reader (`store/agy/transcript.rs`)

`transcript_full.jsonl` flushes atomically per `\n`-terminated step and gives fast streaming/live-tailing and `GlobalFind` line prefiltering, enriched in one pass from read-only `conversations/<uuid>.db` (`BTreeMap<u64, DbStepInfo>`) to cover three verified gaps:

1. **Esc-canceled steps are omitted from JSONL:** Interrupting a tool writes DB `status = 6 (CANCELED)` with no JSONL line, creating an index gap (`1 -> 3`) that breaks naive sequential pairing.
2. **Backgrounded `run_command` freezes at `RUNNING` in JSONL:** DB `steps.status` updates in-place to `3 (DONE)` or `7 (ERROR)` and `.system_generated/steps/<idx>/output.txt` gets the final output, while JSONL stays `status: "RUNNING"`.
3. **Metadata missing from JSONL:** `cwd` (`trajectory_metadata_blob` field `1.1` / `7`), `git_branch` (field `1.4`), `/rename` title (`conversation_summaries.db.title` / `annotations/<uuid>.pbtxt`), `has_subtrajectory`, and `call_id` live outside JSONL.

**Exact tool-call pairing:** In `conversations/<uuid>.db`, `PLANNER_RESPONSE` (`step_type = 15`) stores `call_id`s at `step_payload.20.7.1` in `tool_calls` order and `GENERIC` (`step_type = 132`) stores its matching `call_id` at `metadata.4.1`. Assign each tool call its DB `call_id`, falling back to synthetic `agy_step_<planner_idx>_<k>` when DB `call_id`s are absent; pair `GENERIC` steps via `metadata.4.1`, falling back to `k = generic.step_index - planner.step_index - 1` (`0 <= k < tool_calls.len()`). Strip any `default_api:` prefix from tool names everywhere (rendering, discovery `tool_counts`, and `search_messages`).

### Step mapping to `RenderedTurn` / `RenderedBlock` / `SessionStats`

| `agy` step | DB `step_type` | Rendered output |
| --- | --- | --- |
| `USER_INPUT` | `14` | Strip all `<ADDITIONAL_METADATA>…</ADDITIONAL_METADATA>` and `<USER_SETTINGS_CHANGE>…</USER_SETTINGS_CHANGE>` blocks; unwrap `<USER_REQUEST>…</USER_REQUEST>` if present. Hide if trimmed text and `media` are both empty (settings-only step). Single-line `/…` with no `media` → `RenderedTurn::Command`; otherwise `RenderedTurn::User`. Load `media[]` (plain paths under `.user_uploaded/`) via `image_file::read_image_file`. |
| `PLANNER_RESPONSE` | `15` | Merge consecutive `PLANNER_RESPONSE` + paired `GENERIC` steps into one `RenderedTurn::Assistant` (`uuid` = first planner step UUID, `uuids` = every merged planner AND paired `GENERIC` step UUID, `fork_uuid` = last merged step UUID including trailing paired `GENERIC`, `edit_uuid` = first text-bearing planner step else `uuid`). Break merge on `USER_INPUT`, `CHECKPOINT`, a non-empty `SYSTEM_MESSAGE`, or `ApiError`. Split trailing `-(low\|medium\|high\|xhigh\|max)` from `model` into `model` + `effort`. Non-empty `thinking` → `RenderedBlock::ThinkingSummary` (never `RenderedBlock::Thinking`, which `Transcript.tsx` hides). Non-empty `content` → `RenderedBlock::Text`. Each tool call → `RenderedBlock::ToolCall`. If `status == "ERROR"` / DB `7` with no normal content → `RenderedTurn::ApiError { timestamp, text }`. If `status == "CANCELED"` / DB `6` → keep any partial thinking/content and append `[Canceled by user]` text block (or `ApiError` if empty). |
| `GENERIC` | `132` | Attach as `ToolCallResult` via DB `call_id` (fallback: `step_index` offset). Loop-strip leading `Created At: …` / `Completed At: …` lines (`strip_step_timestamps`, handling stacked double headers verified in `agy 1.5.15`). `is_error = status == "ERROR" \|\| db_status == 7`. After scanning JSONL, inject any DB-only `step_type = 132` steps with `status IN (6, 7)` as `[Canceled by user]` / error (`is_error: true`). For JSONL `RUNNING` steps whose DB `status IN (3, 7)`, backfill from `.system_generated/steps/<idx>/output.txt`. Load `media[]` (`file://` URIs, percent-decoded) into `result.images`. |
| `SYSTEM_MESSAGE` | `101` | Strip optional `<SYSTEM_MESSAGE>…</SYSTEM_MESSAGE>` wrapper. Find all `(?m)^\[Message\]\s+timestamp=(\S+)\s+sender=(\S+)\s+priority=(\S+)\s+content=` headers and slice each body to the next header or EOF (preserving multi-line Markdown reports). A step with no `[Message]` header (a reminder to the model) and each `sender=system` notice render as `RenderedTurn::System { timestamp, content }` with the body out of its wrapper, shown or hidden by the appearance mode's system-lines setting. `sender=<cid>/task-<N>` → shell `TaskNotification` (`completed`/`failed` by exit code, summary `"Background task #<N> <status>"`) + trigger `steps/<N>/output.txt` backfill; `sender=<subagent-uuid>` → read role from `.system_generated/subagents/<sub-uuid>.json`, else from the `Role` of the `invoke_subagent` call whose result names that id (a fork's copy has no manifests), else `"Subagent"`; emit prose `TaskNotification` (`summary: "Agent <Role> finished"` so `proseTask()` renders Markdown). |
| `CHECKPOINT` | `23` | Mark all prior turns `editable: false`, emit `RenderedTurn::Compaction { messages_before }` (resetting segment count), and emit `RenderedTurn::Summary { timestamp, content }` when summary text is present. Include token usage in lifetime `stats.tokens`, exclude from `stats.context_tokens`. |

**Token accounting (`SessionStats`):** `tokens.input = sum(input_tokens)`, `tokens.output = sum(output_tokens)`, `tokens.cache_read = sum(cache_read_tokens)`, `tokens.cache_creation = 0` (omitted in `StatsPanel` when `provider === "agy" && cache_creation === 0`), and `context_tokens = last_non_checkpoint_planner.input_tokens + last_non_checkpoint_planner.cache_read_tokens`.

**Subagent efforts (`crates/core/src/session/subagents.rs`):** Dispatch `agent_efforts(session_file)` on `Provider::from_path`: for `Agy`, read `brain/<cid>/.system_generated/subagents/*.json` (`{ conversationId, subagentDescriptor, spawnStepIndex }`), resolve `spawnStepIndex` against `<cid>.db` (`GENERIC`/`INVOKE_SUBAGENT` → `metadata.4.1` `call_id` or offset fallback; `PLANNER_RESPONSE` → match `subagentDescriptor` role/type in order against that step's `invoke_subagent` calls), and read the subagent's effort from the first `PLANNER_RESPONSE` line with a non-empty `model` in `brain/<sub-uuid>/.system_generated/logs/transcript_full.jsonl` via `split_model_effort(&model).1`.

### Live tailing & 0-step watching (`store/watcher.rs`, `commands.rs`, `toolResults.ts`)

- **Never create directories inside `agy`'s `brain/` directory.** `watcher::watch_agy_session(db_path, tx) -> (FileWatcher, AgyLogs)` in `crates/core/src/store/watcher.rs`:
  - Watches `<agy_root>/conversations/` (`NonRecursive`), passing events whose filename starts with `<uuid>.db` (`.db` and `.db-wal`: 0-step first writes, Esc-canceled DB-only steps, background `run_command` status updates).
  - Watches `<agy_root>/annotations/` (`NonRecursive`, when present), passing `<uuid>.pbtxt`, so `/rename` retitles the open transcript at once.
  - Watches `brain/<uuid>/.system_generated/logs/` when it exists (passing `transcript_full.jsonl`). For a 0-step session it does not exist yet: `AgyLogs` holds a `Weak` to the watcher, and the tail calls `AgyLogs::watch()` on every wake, adding `logs/` the first time it is there, so JSONL flushes later than the WAL commit are never missed.
- **Events:** the existing `session-updated`, `session-tool-results`, `session-title` and `session-stats`, to the owning window (`commands::agy_tail_loop`, 80 ms debounce shared with Claude's `tail_loop` through `next_change`).
- **Re-render and diff (`store/agy/tail.rs`):** `agy` settles steps in place after exporting them (a DB-only canceled call, a backgrounded command whose row and `steps/<idx>/output.txt` change after its line stays `RUNNING`, a subagent report arriving later), so instead of tracking pending calls across batches, `Tail` keeps the render the window shows and, on each wake, re-renders the session (`transcript::open`) and reports what changed (`Delta`):
  - Turns are matched by position while kind and head step id agree (steps only append). A result that appeared on a call already shown is a `ToolResultUpdate`; one that changed text or error state is a `ToolResultUpdate { replace: true }` (`#[serde(default, skip_serializing_if = "std::ops::Not::not")] pub replace: bool` in `render.rs`; `toolResults.ts` applies an update when `!b.result || u.replace`).
  - The last shown turn growing (a reply going on after its tool result, or a canceled step's `[Canceled by user]`) is sent as an assistant turn with the same `uuid`, carrying only the new blocks and step ids and the new `fork_uuid`; every turn past the shown ones is sent whole.
  - `title` and `(stats, event_count)` are sent when they differ from the shown render's.
  - A divergence in the shown prefix (not observed, since steps only append) leaves the shown turns as they are until the session is reopened.
- **Frontend live-append merging & bookmark consistency (`useSessions.ts` & `Transcript.tsx`):**
  - `toolResults.ts::appendTurns`: an appended `RenderedTurn::Assistant` whose `uuid` is the trailing assistant turn's continues it (blocks appended, new `uuids` unioned, `fork_uuid` taken), matching full-open rendering; a live `RenderedTurn::Compaction` flips `editable: false` on prior turns. Keying the merge on the shared `uuid` leaves Claude's tail, whose appended turns never repeat one, unchanged.
  - In `Transcript.tsx:784-786`, compute `matchedBookmarks = turn.uuids.filter((u) => bookmarkSet.has(u))` (checking `matchedBookmarks.length > 0 || bookmarkSet.has(turn.uuid)` for highlight). When toggling *off* a bookmarked merged turn, remove the matched UUID(s) from `matchedBookmarks` rather than blindly passing `turn.uuid` to `handleToggleBookmark` (which would otherwise add a duplicate bookmark when a non-primary merged step UUID was bookmarked).

### Search, previews, branch resolution & `ccm session` CLI

- **`store::search_messages`:** Dispatch per `SearchFile` on `Provider::from_path(&sf.path)`:
  - `only_uuids = Some(us)` (`is:bookmarked`): render turns via `store::agy::transcript::render_session` (without loading images), match any UUID in `turn.uuids()` against `us`, and apply all `MessageFilters` over turn texts + `ToolPreview`s.
  - `only_uuids = None`: stream `transcript_full.jsonl` directly (zero SQLite open), applying the raw-line case-insensitive prefilter only when `query_lower` is non-empty **and contains none of `"`, `\`, or `\n`** (skipping raw prefilter for queries with characters that JSON escapes so matches inside JSON strings are never dropped), inspect only `USER_INPUT` (unwrapped, non-empty) and `PLANNER_RESPONSE` (`content` + `tool_calls`), strip any `default_api:` prefix before matching `f.tool` or emitting `ToolPreview.name`, and mint `uuid = Some(agy_step_uuid(cid, step_index))`.
  - Forward `tool: h.tool` on `MessageHitDto` in `crates/app/src/commands.rs:104-111` (currently dropped before reaching `GlobalFind.tsx`).
- **`store::message_previews` & `store::message_snippets`:** Dispatch on `Provider::from_path(path)`. For `Agy`, match `wanted` against **every UUID in each merged turn's `uuids`** and fall back to `ToolPreview` formatting for tool-only assistant turns so a `forked_from_message` pointing at a trailing merged `GENERIC` step or tool-only assistant turn resolves cleanly.
- **`commands::resolve_branch_messages` (`commands.rs:683`):** Parse each parent file **once** via provider-dispatched `store::open_rendered_session(path, String::new(), None)` (avoiding double SQLite+JSONL parses for Agy), extracting both `on_path` (across `User`, `Assistant`, and `Command` turns) and the snippet (text or tool-call fallback) from the rendered turns.
- **`Doc::from_rendered` refactor (`crates/core/src/session/reader/mod.rs`):**
  - Add `pub provider: Provider` to `Doc` and `DocMeta { path, file_bytes, recaps, abandoned }`. Refactor `Doc::from_session` to delegate to `Doc::from_rendered(render_session(session), meta)` without fabricating Claude `Event`s.
  - `Doc::open(path)` resolves `paths::agy_db_from_transcript(path)` to its sibling `conversations/<uuid>.db` if the user passed `brain/<uuid>/.system_generated/logs/transcript*.jsonl`, then dispatches `Provider::Agy` to `store::agy::transcript::open_for_reader(db_path)` (`file_bytes` = `.db` + `-wal` + `transcript_full.jsonl` size; `abandoned = 0`).
  - Extend `reader/mod.rs::input_text` (`run_command`, `edit_file`, `replace_file_content`, `multi_replace_file_content`, `write_file`, `write_to_file`) and `call_summary` (`run_command`).
  - Extend `reader/view.rs`: `prompts()` (`ask_question`), `commands()` (`run_command`), `files()` (classify tool name **before** inserting into `by_path`, supporting `Path`/`TargetFile`/`AbsolutePath` and `read_file`/`view_file`/`edit_file`/`write_file`/`write_to_file`/`replace_file_content`/`multi_replace_file_content`), `sidecars()` (count `*.json` in `agy_subagents_dir`, `0` workflows), `info()` (print `provider <claude|agy>`), and `info_json()` (`"provider"`).
  - Extend `paths::resolve_session(&Roots, &str)` to accept direct `.jsonl`/`.db` paths and scan both `<claude>/projects/*/*.jsonl` and `<agy>/conversations/*.db` (computing 8-char uniqueness across both roots combined).
  - Extend `crates/cli/src/lib.rs`: add `--agy-root <PATH>` alongside `--root <PATH>`. **Isolation rule:** when `--root` is explicitly passed *without* `--agy-root` (and `CCM_AGY_ROOT` is unset), set `Roots.agy = None` (and symmetrically when `--agy-root` is passed without `--root`, set `Roots.claude = None`) so scripts and tests passing `--root /tmp/fixture` never leak real `~/.gemini/antigravity-cli` sessions. Update `ccm --print` to show a `claude`/`agy` provider column, and update `skills/session-read/SKILL.md` to document `agy` session IDs and `.db` paths.

## Status machine (`session::status` & `scan_activity`)

`crates/core/src/session/status.rs` keeps `FileTurn` a **pure function of the transcript** (zero cache poisoning, preserving `sources_interleave_freely`) and adds one orthogonal region for external process-lock and DB-run evidence:

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalState {
    /// External process holds presence.lock and is actively working (DB status == RUNNING).
    Running,
    /// External process holds presence.lock but is parked idle (DB status == IDLE, e.g. permission prompt).
    IdleParked { since: i64 },
    /// No external process holds presence.lock (or ccm is currently tearing down its own PTY).
    Free,
}
```

- Add `Input::External { at: i64, state: Option<ExternalState> }` and `#[serde(default, skip_serializing_if = "Option::is_none")] pub external: Option<ExternalState>` to `SessionState` (`None` for Claude; `Some(Running | IdleParked | Free)` for Agy).
- **Transition-stamped `IdleParked { since }`:** `Shared` (`crates/app/src/shared.rs`) persists `external_parked_since: HashMap<String, i64>` across poll ticks (transition-memory matching `Report::step`): when an Agy session enters the locked+`IDLE` state, stamp `now` once and reuse that stored timestamp across subsequent ticks while it remains parked; remove the entry when it leaves `IdleParked`. This ensures `IdleParked { since }` neither advances on every 3 s poll (which would spam `Unread` after viewing) nor trusts `conversation_summaries.last_modified_time` (which `/rename` mutates).
- **Update `verdict()` (`status.rs:313-322`):** When `(FileTurn::Empty, None)`, do **not** short-circuit to `Status::Empty` if `s.external` is `Some(ExternalState::Running | ExternalState::IdleParked { .. })`; route through `speaker()` so an external 0-step `agy` session mid-first-turn reports `Running` / `YourTurn` instead of `Empty`.
- **Update `speaker()`'s unhosted (`terminal: None`) arm:**
  - `Some(ExternalState::Running)` → `(!awaiting, None)` — external long tool calls >180 s stay `Running` instead of decaying to `Stalled`, and relaunching an external `agy` session right after closing a ccm PTY works immediately without being suppressed by `s.exited_at` (`TerminalState::tearing_down` already prevents any 3 s teardown flash while ccm's own PTY is exiting).
  - `Some(ExternalState::IdleParked { since })` → `(false, (!awaiting).then_some(since))` — an externally permission-parked `agy` session renders `YourTurn` (`Unread`/`Idle`) without ever mutating `FileTurn` or poisoning `discover.rs`'s cache.
  - `Some(ExternalState::Free)` → `(false, None)` — a crashed/`SIGKILL`ed mid-turn `agy` session becomes `Status::Stalled` → `Indicator::Idle` immediately, NEVER false `Unread`.
  - `None` → unchanged Claude `now - at < RUNNING_STALE_SECS && exited_at` rule.
- Add `"ask_question"` to `USER_BLOCKING_TOOLS` in `crates/core/src/session/event.rs`.
- **Hosted `agy` terminals:** `agy 1.5.15` natively speaks `OSC 7501` wire-compatible with `program_status.rs` (`PROBE_REPLY = b"\x1b]7501;?\x07"`), reporting `working`, `blocked:kind=auth|permission|question`, `done`, and `idle` (outranking `external` and `BUSY_MIN_BYTES = 256` fallback).
- **Pure `agy` `FileTurn` rules (shared by `discover` and `scan_activity`):**
  - Timestamp `at` is ALWAYS the last real conversation step's timestamp — NEVER `conversation_summaries.last_modified_time` (so `/rename` never marks a session `Unread`).
  - `awaiting_input = true` (`FileTurn::User { at }`) iff the last real step is a terminal `PLANNER_RESPONSE` (no unanswered tool calls, or error/canceled) OR a `PLANNER_RESPONSE` calling a `USER_BLOCKING_TOOLS` tool (`ask_question`) with no result.
  - Otherwise (`USER_INPUT`, `GENERIC`, `SYSTEM_MESSAGE`, or `PLANNER_RESPONSE` with unanswered non-blocking tool calls) → `FileTurn::Claude { at }`.
- **`store::scan_activity(&Roots, recent_secs) -> Vec<ActivitySample>`:** Return `ActivitySample { id, last_event_at, awaiting_input, external }` (with `external` initially reporting whether the session is `Running`, `IdleParked` without `since`, or `Free`, which `Shared` turns into transition-stamped `ExternalState::IdleParked { since }`). Gate `agy::scan_activity`'s `conversation_summaries.db` status query on a cached `max(summaries_db_mtime, summaries_wal_mtime)` so idle polls perform zero SQLite opens. Include every local session whose `wal_mtime` is within `recent_secs`, OR whose `presence/<id>.lock` is `F_WRLCK` (cheap dir scan so >60 s external builds stay active), OR whose cached `conversation_summaries.db` row has `status == RUNNING` (so crashed ghosts immediately receive `ExternalState::Free`). For sessions in `TerminalState::tearing_down`, `activity::stamp_hosted` forces `external = Some(ExternalState::Free)` so a closing PTY never flashes back to unhosted `Running` during the `SIGTERM` grace window.
- **`activity::derive()` (`crates/app/src/activity.rs:108-117`) & `status_file.rs`:** When minting rows from cached `SessionSummary` (skipped by `scan_activity`), set `state.external = Some(ExternalState::Free)` for `Provider::Agy` so a session crashed 90 s ago never falls into Claude's 180 s backstop. `status_file.rs` intentionally omits 0-turn / `pending:*` sessions (matching Claude's `status_file.rs:90`).
- Update `crates/core/tests/session_status.rs` property tests to include `Input::External` as an interleaving source and cover `Free` crash → `Stalled`, `Running` >180 s → `Running`, `Empty` + `ExternalState::Running`/`IdleParked` (0-step first turn), post-`exited_at` external `Running`, `IdleParked` → `YourTurn`, and hosted `Report` precedence.

## Arbitrary-step forking (`store/agy/fork.rs`, Increment 3)

**Verified 2026-11-25 on `agy` 1.5.16** (a signed-in throwaway `HOME`, forks made by `fork.rs`, resumed with `agy --conversation` in the TUI and with `-p`):

- A fork ending on a `USER_INPUT (14)` resumes idle: the TUI shows the trailing prompt and does not run it; the next prompt appends after it (two consecutive `USER_INPUT` steps) and the turn completes. A fork ending on a `PLANNER_RESPONSE (15)` whose call has no result step resumes idle too, the orphaned call neither shown nor re-run. Neither cut needs a guard; snapping over paired results (step 2) keeps the UI's cuts on whole turns anyway.
- Native `/fork` forks only at the tip: it copies every step and every `executor_metadata` / `gen_metadata` row verbatim (no clamping), mints new `trajectory_meta` ids, rewrites `trajectory_metadata_blob` fields `2`, `3` and `6`, and writes one `parent_references` row `{1: src_trajectory_id, 2: last_idx, 3: 4, 4: step_type, 5: 2, 6: src_cascade_id}`. It leaves `brain/<src>` references in the copied step payloads and gives the fork a `brain/` of only empty `.user_uploaded/` and `scratch/`, so its externalized outputs dangle once the parent is deleted; `fork.rs` rewrites and copies them instead.
- `executor_metadata` rows each end at their field `3` (`last_step_idx`); `gen_metadata` field `2` lists every step a generation produced, results included (`[1, 2]`). On forks with a clamped row, `agy` appends its next execution's row after it (`3: 6`, `3: 7` → new `3: 10`) and resumes normally.

When the user triggers **Fork from here** on a turn in an `agy` session (`commands::fork_session` dispatches on `Provider::try_from_path(&file_path)`, derives `agy_root` via `paths::agy_root_from_db`, rejects any non-`None` `custom_title` for Agy rather than silently dropping it, and never calls `default_claude_root()`):

1. **Preflight lock guard (hard error, nothing touched):** Probe `presence/<src>.lock` via `presence::is_locked` **upfront** before copying the `.db` or `brain/`. If locked, return `Err("Cannot fork session <id>: it is currently open in an external Antigravity CLI process. Close it first.")` so we never copy a mutating `brain/` directory or risk a torn WAL clone.
2. **Resolve cutoff & snap over paired results:** Match `agy_step_uuid(src_cid, idx) == cut_uuid` against `steps.idx` to get step `K`. If `step[K]` is `PLANNER_RESPONSE (15)`, defensively snap `K` forward over any contiguous result steps answering one of its calls (by DB `call_id`, else contiguous).
3. **Detach the subagents started up to `K`:** `agy`'s own `/fork` refuses a conversation that started subagents; ours forks it and cuts the link instead. Each subagent is its own conversation answering to the source, so a fork naming it could reach it: with the source's id in its history, a fork's `send_message` lands in that subagent's `messages/undelivered/` queue with the fork as sender, to be run (and answered to the fork) when `agy` next wakes it (verified 2026-11-25). The subagents are the conversations named by the source's manifests with `spawnStepIndex <= K` and by the `"conversationId"` in the payload of each result step `<= K` answering an `invoke_subagent` call (`metadata.4.2`). Step 6 gives each a fresh UUIDv4 that names no conversation, and the fork's `brain/` copy leaves out `subagents/` and `messages/`. Verified on `agy` 1.5.16 with forks of a real parent:
   - cut after the report: history and answers intact; `send_message` to the subagent fails with `recipient "<fresh id>" not found`, and nothing is created under the fresh id;
   - cut after the start but before the report: on resume `agy` posts `[Notice] All your subagents and background tasks have been stopped due to server restart…`; the model finds the subagent gone (`manage_subagents`: 0 active, `send_message`: not found) and starts a new one, linked to the fork, which reports and finishes the turn;
   - in both, the source and its subagent are byte-for-byte unchanged.
4. **Table, column & `step_format` sanity check:** Inspect `PRAGMA table_info(<table>)` for `trajectory_meta` (`trajectory_id`, `cascade_id`), `steps` (`idx`, `step_type`, `has_subtrajectory`, `step_payload`, `task_details`, `render_info`, `error_details`, `step_format`), `gen_metadata` (`data`), `executor_metadata` (`data`), `parent_references` (`idx`, `data`), and `trajectory_metadata_blob` (`id`, `data`), and verify `SELECT COUNT(*) FROM steps WHERE idx <= ?1 AND step_format != 0` equals `0`. Abort cleanly via RAII `TempCleanup` without leaving partial files if `agy` changed schema or step encoding.
5. **DB copy:** Mint `new_cascade_id = Uuid::new_v4()` and `new_trajectory_id = Uuid::new_v4()`. With no `agy` holding the lock the source's `.db` and `-wal` are at rest, so both are copied into a private staging dir `conversations/.ccm-fork-<new_id>.tmp/` (no `-shm`: SQLite rebuilds the WAL index on open) and the lock is probed again, refusing a copy an `agy` started during it may have torn. The copy is opened read-write; the source is only ever read. Checks 4 and 3 run on the copy.
6. **Rewrite identity & embedded `brain/` paths:**
   - Update `trajectory_meta` with `new_trajectory_id` and `new_cascade_id`.
   - Rewrite `trajectory_metadata_blob` (`id = 'main'`) preserving all unknown top-level fields (`15`, `18`, etc.) verbatim: update field `2` (`created_at` Timestamp = now), field `3` (new meta UUID), field `6` (`new_cascade_id`). (App-triggered forks always stay in the source workspace, so no dead `target_cwd` rewrite path in `fork.rs`; cross-cwd URI rewriting for `guided.sh copy` lives in one shared helper that percent-encodes `file://` URIs, patches inner field `1` of `WorkspaceMetadata` and field `7`, and clears `git_root_uri`/`git_repo_proto`/`git_branch` when moving outside the source repo.)
   - **Rewrite embedded `brain/<src_uuid>` paths:** In `steps` (`WHERE idx <= K`, verified `step_format == 0`), replace literal ASCII `brain/<src_cascade_id>` (when followed by `/` or any non-hex boundary, covering both `brain/<uuid>/...` and bare `brain/<uuid>` directory references) with `brain/<new_cascade_id>` across `step_payload`, `task_details`, `render_info`, and `error_details` (strict 36→36 byte substitution preserves protobuf wire lengths verbatim and **strictly leaves `steps.metadata` provenance IDs untouched**). Apply the same `brain/<src_cascade_id>` → `brain/<new_cascade_id>` boundary rewrite on lines copied into the fork's `transcript_full.jsonl` / `transcript.jsonl`, so deleting the parent never breaks the fork's images, artifacts, scratch files, or externalized step outputs.
   - **Swap each detached subagent's id** (step 3) for its fresh one wherever it appears whole (bounded by non-hex, non-`-` bytes on both sides) in the same four columns and exports: its spawn result, its `logAbsoluteUri`, and the `sender=` of its reports. Same-length, so wire lengths hold.
7. **Truncate/clamp post-fork rows & append lineage:**
   - `DELETE FROM steps WHERE idx > K`.
   - `gen_metadata`: decode field `2` (`step_indices`) accepting **both** packed varints (wt=2) and unpacked varints (wt=0). Delete rows where *all* indices are `> K`; if a row spans `K`, filter its field `2` indices to `<= K` and re-encode preserving unknown fields.
   - `executor_metadata`: because a single `executor_metadata` row can span the entire conversation (`last_step_idx = 49`), do **not** delete spanning rows; in `idx` order, delete the rows that start past the cut (the previous row's `last_step_idx >= K`), and **clamp** field `3` (`last_step_idx`, wt=0) to `min(last_step_idx, K)` while preserving all unknown fields.
   - `battle_mode_infos(idx PK, data)` (optional table): if present, clear it (`DELETE FROM battle_mode_infos`).
   - Append to `parent_references` at `idx = COALESCE(MAX(idx), -1) + 1`: `{1: src_trajectory_id, 2: K, 3: src_trajectory_type, 4: step[K].step_type, 5: 2, 6: src_cascade_id}`.
8. **Atomic finalize ordering (`brain/` BEFORE `.db`):**
   - Clone `brain/<src>/` to `brain/.ccm-fork-<new_id>.tmp/` (symlinks recreated as links) using a **denylist** so no rewritten `brain/<new_uuid>/...` path ever dangles: copy all top-level artifacts and directories (including `.user_uploaded/`, `scratch/`, artifacts, and `.system_generated/logs/media/`) verbatim, skipping **only** `.system_generated/logs/chunks/`, `.system_generated/messages/`, `.system_generated/subagents/`, and `.system_generated/steps/<N>/` where `N > K`, while filtering `.system_generated/logs/transcript_full.jsonl` (and `transcript.jsonl` if present) to `step_index <= K` with the `brain/<src_cascade_id>` → `brain/<new_cascade_id>` rewrite. Atomically rename to `brain/<new_id>/`. Do **not** copy `annotations/<src>.pbtxt`.
   - Run `PRAGMA wal_checkpoint(TRUNCATE)` on the temp DB, close connection (which removes its `-wal`/`-shm`), `chmod 0600`, and atomically rename into `conversations/<new_id>.db` **last** so discovery never observes a `.db` without its `brain/`. An RAII `Staging` guard removes both staging dirs, and a `brain/<new_id>/` already moved into place, on any failure.
9. **Result & metadata:** Return `CommitResult { new_session_id, new_path, repairs: vec![], provider: Provider::Agy }`. Never write `session-meta.json` from Rust (`Transcript.tsx` inherits source tags through `useSessionMeta`, and `CommitResultBanner.tsx` formats `agy --conversation <new_session_id>`). Left-join discovery surfaces the fork immediately without writing `conversation_summaries.db`.

## Permanent deletion (`store/agy/delete.rs`, Increment 3)

`commands::delete_session` dispatches on `Provider::try_from_path(&file_path)` (deriving `agy_root` via `paths::agy_root_from_db`, never calling `default_claude_root()` for Agy paths):

1. **Preflight lock guard (hard error, nothing touched):** Probe `presence/<id>.lock` via `presence::is_locked`. If locked, return `Err("Cannot delete session <id>: it is currently open in an external Antigravity CLI process. Close it first.")`. Before invoking `delete_session`, `App.tsx::trashSessions` unconditionally awaits `terminal_close(session_id)` for each session being deleted (a cheap no-op when unhosted, eliminating any stale-`activity.hosted` race and guaranteeing any hosted `agy` PTY is reaped and `presence/<id>.lock` is `F_UNLCK`).
2. **Primary per-session removal FIRST (hard error if `.db` removal fails):** Remove `conversations/<id>.db` first (canonical discovery marker), then `-wal`, `-shm`, optional `.pb`, `brain/<id>/`, `annotations/<id>.pbtxt`, and `presence/<id>.lock` **last** (ignoring `NotFound`).
3. **Best-effort secondary cache cleanup (warn on error, never fail an already-completed Step 2):**
   - `conversation_summaries.db` (if present): `PRAGMA busy_timeout = 5000`, `BEGIN IMMEDIATE` transaction deleting `<id>` from `conversation_summaries`, `conversations_fts`, and `conversation_parents` (`conversation_id = ?1 OR parent_id = ?1`).
   - `jetbox_summaries_proto.pb`, `cache/conversation_metadata.json`, and `cache/last_conversations.json`: **always** perform best-effort stripping of `<id>` via atomic temp (`chmod 0600`) + rename so `agy`'s own `/resume` picker does not show zombie entries even when another `agy` tab is open. Atomic rename prevents torn files; because `conversations/*.db` is the canonical source of truth, any rare concurrent lost update to these unlocked cache files self-heals on `agy`'s next startup reconcile (and `claude-manager` itself never resurrects the deleted session because discovery requires `conversations/<id>.db` on disk).
   - **Never modify `history.jsonl`:** It is un-locked `O_APPEND` shared by live `agy` processes, does not resurrect deleted sessions, and Claude deletion never touches `~/.claude/history.jsonl`.
   - **Frontend metadata hygiene:** After fulfilled deletes, `App.tsx` prunes the deleted Agy session IDs from `session-meta.json` through `useSessionMeta` (`dropSession`; a trashed Claude session keeps its entry, since it can come back), keeping `session-meta.json` strictly single-writer in the frontend.
   - Step 3's failures come back from `store::agy::delete::delete` as warnings, which `commands::delete_session` logs; the delete itself has succeeded.
4. **Distinct permanent-delete UI & error surfacing:**
   - Single-row `⋯` menu & right-click menu: Claude stays `Delete` → `Confirm delete`; Agy uses `Delete` → `Confirm permanent delete` (tooltip noting it cannot be undone).
   - Multi-select bulk bar & right-click (`lib/stopPrompt.ts::deleteLabels`, one set of labels for every delete control): all-Claude `Delete N sessions` / `Confirm delete N`; all-Agy `Delete N permanently` / `Confirm permanent delete (N)`; mixed `Delete N (K permanent)` / `Confirm delete N (K permanent)` with a tooltip explaining trash vs permanent delete. The bulk bar shows `Delete` until armed.
   - **`ConfirmStopDialog` (`kind === "delete"`):** Pass `deleteTargets={deletePrompt.all}` (distinct from `sessions={deletePrompt.working}`!) so `after` copy reflects ALL sessions being deleted—never claiming *"moves to the trash"* when idle Agy sessions are in the batch alongside a working Claude session.
   - **`App.tsx` error & `target` guard:** Check `Promise.allSettled` per session; call `setTarget(null)` **only** if `target.sessionId` was in the **fulfilled** set (never kicking the user out of an externally locked session whose delete was rejected), and show rejected errors in a dismissible `deleteError` banner next to `openMissing`.

## Embedded `agy` terminal, `+ New` binding & graceful teardown (Increment 2)

### Binary discovery, argv & theme

**Mode and permission precedence (verified 2026-11-25 on `agy` 1.5.16):** `agy` accepts `--mode plan`, `--sandbox` and `--dangerously-skip-permissions` together (TUI status line shows `plan`). Its changelog: the skip flag "only skips tool permission prompts, so plans wait for your review again" in plan mode, and commands on the system denylist stay blocked. `--mode` takes `accept-edits`, `auto` and `plan`; `--mode default` and unknown values are ignored silently and `agy` starts in its own saved Agent Mode (now `auto` by default). Settings says so under the agy flags.

- `agy_terminal::find_agy(override_path)` (`crates/app/src/agy_terminal.rs`) checks Settings `sessions.agy.binaryPath` first (expanding leading `~/`, refusing a non-executable with a message naming Settings), else `terminal::find_program("agy", …)`, the search `find_claude` uses too: `login_path()` → `interactive_path()` (both cached) → `~/.local/bin`, `/opt/homebrew/bin`, `/usr/local/bin`. No `claude-tracked` wrapper. The Tauri command `check_agy_binary(override_path)` returns `{ path, error, overridden }` with the resolved path, for Settings and the `+ New` menu.
- **Environment & spawn isolation:** `CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS` is removed from the `agy` child's environment. `agy_terminal::home_for` (pure) decides the home: a `CCM_AGY_HOME` other than the real home is passed as `HOME`, and `agy` then writes to `$CCM_AGY_HOME/.gemini/antigravity-cli` (`write_root`), which is where binds and the fallback look. Without one, the agent or guided copy (`agent_bridge::mode() != Off`) or a set `CCM_AGY_ROOT` makes `terminal_open` refuse `Provider::Agy` with an actionable error instead of writing to the real `~/.gemini/antigravity-cli`. (Manual verification of the live embedded `agy` PTY uses plain `make dev`; the proofs run `scripts/fake-agy` under a sandbox home, see below.)
- **Launch argv (with allowlisted `--mode`):**
  - `--mode <val>` only for `auto`, `accept-edits` or `plan`; `default` (labelled *Saved* in Settings) and any unknown value omit it, leaving `agy` its own saved mode.
  - **Resume:** `agy --conversation <uuid>` plus configured flags (`--dangerously-skip-permissions` when `autoApprove`, allowlisted `--mode`, `--sandbox` when enabled). **Never pass `--log-file` on resumed sessions**, keeping `agy`'s own `~/.gemini/antigravity-cli/log/cli-*.log` intact.
  - **Fresh (`+ New`):** same flags without `--conversation`, plus `--log-file <temp_dir>/ccm-agy-logs-<uid>/agy-<ccm_pid>-<pty_key>.log` (using `std::process::id()` as `<ccm_pid>`) inside a `0o700` private dir verified owned by `getuid()` and not group/world accessible, pre-created `0o600` (`create_new`). Teardown unlinks it once the process is reaped; startup `lib.rs::setup` sweeps stale `agy-<dead_pid>-*.log` files where `libc::kill(pid, 0) == -1 && errno == ESRCH` (never treating `EPERM` as dead), which covers an app killed by a signal, whose exit path never ran.
- **Theme & keyboard:** `agy` queries `OSC 11;?` at startup, answered natively by `@xterm/xterm` v6; ANSI colors follow `terminalTheme.ts` live across Dark/Light switches. `Shift+Enter` (`\x1b\r`) inserts a newline.

### `ptyKey` vs `sessionId` contract & `+ New` binding

`agy` has no `--session-id` flag and mints no UUID until the first prompt is submitted (~109 ms after Enter).

```mermaid
stateDiagram-v2
    [*] --> Pending : "+ New (Agy) -> ptyKey, sessionId = pending:<uuid>"
    Pending --> Bound : "log tail / fallback sees <uuid> (no collision)"
    Pending --> Conflict : "resolved <uuid> already hosted by another PTY"
    Pending --> Exited : "process exits before first prompt"
    Bound --> Exited : "process exits or tab closed"
    Conflict --> Exited : "process exits or tab closed"
```

- **Rust `TerminalState` (`crates/app/src/terminal.rs`):**
  - `ptys: HashMap<String, PtyHandle>` keyed by immutable `pty_key: String` (UUID v4).
  - `session_to_pty: HashMap<String, String>` maintaining a strict 1-to-1 bijection (`current session_id -> pty_key`). **`TerminalState::owner(&self, session_id)`** (used by `session_link.rs:104`, `open_decision`, and `close_guard.rs`) resolves through `session_to_pty` → `ptys`, and `Hosted.session_id` always reports the current bound or pending `session_id`.
  - `tearing_down: BTreeSet<String>` tracking `session_id`s whose PTY was taken for stopping and is not yet reaped, for both providers (a Claude teardown lasts milliseconds), preventing both 3 s zombie `Running` flashes and spurious `external_lock` errors in other windows; the poller passes it to `activity::stamp_closing`, which sets `external = Some(Free)` on those rows.
  - `exited: HashMap<String, i64>` recording real `session_id` exit timestamps (never `pending:*`).
  - `PtyHandle` adds `pty_key`, `session_id`, `shared_session_id: Arc<Mutex<String>>` (the reader's copy, for the id its `terminal-exit` names; lock order always `TerminalState` → `shared_session_id`), `pending_id: Option<String>`, `provider: Provider`, `log_file: Option<PathBuf>`, `bind_stop: Arc<AtomicBool>` and `first_enter: Arc<AtomicI64>` (stamped by `write` on the first `\r`). `Hosted` adds `provider`.
- **One-shot binding with fallback (`agy_terminal::BindWatch`):** a thread per pending tab reads its `--log-file` every 150 ms for `Streaming conversation <uuid>` (still the wording in `agy` 1.5.16, and logged for resumed conversations too). Fallback, if the wording ever changes: from 2 s after the first `Enter`, about once a second, the `<agy_root>/conversations/*.db` files born since the PTY's spawn (file birth time, so no snapshot is kept) whose `presence/<uuid>.lock` is `F_WRLCK`, whose `cwd` matches the PTY's and which no terminal of ours runs; exactly one candidate binds. The watch stops on bind, on conflict, or when the PTY is taken for teardown.
- **Command & event contracts (`commands.rs`):**
  - `new_session(cwd, provider?) -> { session_id, file_path, provider }`: for `Agy`, validates `cwd` dir (does not require `~/.claude`), returns `session_id: "pending:<uuid-v4>"`, `file_path: ""`, `provider: "agy"`.
  - `async fn terminal_open(session_id, file_path, rows, cols, new_cwd?, provider?, pty_key?, force?, window, app) -> TerminalOpenResult { status /* "started"|"reused"|"busy"|"external_lock"|"closing" */, pty_key?, owner? }`:
    - **Zero boot-byte drop & `Reuse` repaint:** `TerminalView` mints `proposedKey = crypto.randomUUID()` and stores it in `ptyKeyRef.current` *before* calling `terminal_open(..., ptyKey: proposedKey)`. Make `openPty()` return a `Promise` so the activation/resume effect (`TerminalView.tsx:262-271`) `await`s `openPtyRef.current()` before calling `terminal_resize(ptyKeyRef.current, ...)`. Rust adopts `proposedKey` on `Spawn`; on `Reuse`, Rust returns its existing `pty_key`, `TerminalView` sets `ptyKeyRef.current = res.pty_key`, and the awaited `terminal_resize` then targets the adopted `pty_key` to trigger a `SIGWINCH` full repaint (recovering any bytes emitted during the IPC round-trip). On `Restart`, frontend mints a fresh `proposedKey`.
    - **`cwd` resolution on resume:** For `Agy`, resolve `cwd` via `store::agy::read_cwd(&file_path)` (never `read_raw`), and check `session_file_exists` against `conversations/<id>.db`.
    - **External lock protocol (with pending-bind race guard):** `commands::taken` evaluates `is_tearing_down` (→ `"closing"`, which the view retries on `terminal-released`) and `open_decision` **before** probing `presence::is_locked`, and again under the lock right before spawning. On `Spawn` for a resumed `Agy` with `!force`, if the lock is held: `bind_own_pending` first binds any pending tab in the same `cwd` whose log names its conversation, then, if exactly one pending tab in that `cwd` was spawned before the requested conversation's `.db` was born, binds it to that conversation; `taken` is re-evaluated (`Reuse`/`Busy`), else `status: "external_lock"` without spawning, and `TerminalView` shows **Check again** (`openPty(false)`) and **Open anyway** (`openPty(true)` → `force: true`).
  - `terminal_input(pty_key, data)` and `terminal_resize(pty_key, rows, cols)` key strictly by `pty_key`.
  - `async fn terminal_close(pty_key?, session_id?)`: resolves by `pty_key` first, else `session_to_pty[session_id]`, else (for `pending:*`) fallback scan on `h.pending_id == Some(sid)`. Keeps `OpenSessionsPane`, `trashSessions`, `requestTakeOver`, and cross-window closes working seamlessly with `sessionId`.
  - Events: `terminal-output` (`emit_to(owner)`: `{ ptyKey, data }`), `terminal-exit` (`emit_to(owner)`: `{ ptyKey, sessionId }`), `terminal-released` (`emit` all windows, emitted strictly **after** child reap: `{ ptyKey, sessionId }`), `terminal-session-bound` (`emit` all windows: `{ ptyKey, oldId, newId, filePath, owner }`), and `terminal-bind-conflict` (`emit_to(owner)`: `{ ptyKey, oldId, conflictId, existingOwner }`).
- **`rekey(pty_key, new_id) -> Rekey` collision safety:** If `session_to_pty` already maps `new_id` to a different `pty_key` (e.g. `/resume <already-hosted-uuid>` in a pending tab), it **does not overwrite** `session_to_pty` or `h.session_id` and returns `Rekey::Conflict`; `agy_terminal::bind` emits `terminal-bind-conflict` and the watch ends. `TerminalView` shows a banner above the xterm (in the layout flow, so it hides no output) with **Close this tab** (`terminal_close(ptyKey)`) and **Switch to existing tab** (`focus_window(existingOwner)` when another window runs it, else opening `conflictId` on its Terminal tab) so the user doesn't leave two live `agy` processes mutating one SQLite DB.
- **Single-owner `terminal-session-bound` & `pending:<nonce>` lifecycle:**
  - `activity.rs::stamp_hosted` takes `&Roots`, adds `provider: Provider` to `PendingSession` (mirrored on frontend `useActivity.ts::PendingSession` and `openSessions.ts::pendingSummary`), and stops dropping non-UUID `pending:*` IDs (setting `file_path: ""` for unbound Agy).
  - `useActivity.ts` subscribes to `terminal-session-bound` to rekey `oldId -> newId` immediately; `closeGuard.ts::workingSessions` resolves running pending/just-bound IDs via `pendingSummary(id, act.pending, act.at)` so `⌘W`/`⌘Q` protects mid-first-turn Agy sessions.
  - **Single-owner bind handling (no dual-listener race):** `terminal-session-bound` is subscribed in **`App.tsx` only**, which calls `TerminalPane`'s imperative `rekey(oldId, newId, filePath)` (`useImperativeHandle`) in the same handler as `setTarget`, so both land in one React commit and `TerminalPane` never sees `target.sessionId === newId` without its view (which would mount a second `<TerminalView>` and start a second `agy`). `useActivity.ts` also rekeys its row on the event.
  - `App.tsx` on `terminal-session-bound`: skip `path_exists` polling while `!target.filePath` (and `clearTimeout` on cleanup); always migrate `lastTab`, `terminalStatus`, and `lastViewed`; update `target` only if `targetRef.current?.sessionId === oldId`; call `refresh()`; and (only in the `owner` window) call `migrateSessionMeta(oldId, newId)` with **non-destructive merge semantics** (`migrateSessionIn(meta, oldId, newId)`: if `newId` already exists in `meta.sessions`, union `tags` only and keep `newId`'s existing `alias`, `note`, and `bookmarks` untouched; delete `oldId`).
  - `TerminalPane.tsx` & `TerminalView.tsx`: a view mounts when `sessionId && (filePath || cwd)`; `opened`, `status` (`Record<viewKey, TerminalStatus>`) and `<TerminalView key={viewKey}>` are keyed by an immutable `viewKey` (`lib/terminalViews.ts`: `withView`, `rekeyViews`, `keptTerminals` dropping views whose session is not current and whose status is not `"live"`). `onStatus` resolves `viewKey -> current sessionId` through a ref to `opened` before reaching `App.tsx`'s `terminalStatus`. `TerminalView` reads `sessionId`, `filePath`, `cwd` and `provider` through a ref, and its xterm, font and activation effects no longer depend on them, so a bind never disposes the xterm.
  - **Orphaned pending tag cleanup:** `meta.sessions[pendingId]` stays across `terminal-exit` while the tab stays open (for Restart); `TerminalPane`'s `onDropped` reports the views it unmounts and `App.tsx` drops the `pending:*` ones' entries (`dropSessionIn`); `session_meta::drop_pending()` strips leftovers **once at startup in `lib.rs::setup`** (never inside `session_meta::load()`, which every new window calls while another's pending tab is live).
  - **`dev_reload`:** `target` is omitted when `sessionId.startsWith("pending:")`, in `App.tsx` and again in `dev_reload::restorable`.
  - **Instant poller wake (`terminal::PollerWake`):** the poller waits with `recv_timeout(3s)` plus 50 ms coalescing, woken (`wake_poller`) on PTY spawn, bind, every `Osc::Report`, and release.

### Non-blocking parallel graceful teardown (`terminal.rs`, `commands.rs`, `lib.rs`)

Empirically verified on `agy 1.5.15`: sending `SIGTERM` while reader threads keep draining the PTY master fd exits cleanly with status `0` in ~2.2 s, leaves `0` orphan processes, and resets `conversation_summaries.db` `status` to `IDLE`. `terminal::teardown(handles: Vec<PtyHandle>, app: Option<&AppHandle>, deadline: Instant)` and a managed `TeardownBarrier` (`Arc<(Mutex<usize>, Condvar)>`, entered by a guard):

- `Provider::Claude` handles: immediate `kill_tree(&mut h.child)` (unchanged).
- `Provider::Agy` handles: the `take*` that removed them from the pool already marked each `session_id` in `tearing_down` → `SIGTERM` to every affected `-pgid` at once → up to `deadline` (`AGY_GRACE`, 3 s, for an interactive close) polling `try_wait()` every 50 ms (keeping `PtyHandle.master` alive so reader threads keep draining and avoid macOS `?Es` `ttywait`) → `kill_tree` (`SIGKILL` to `-pgid` + `wait`), for stragglers and anything a graceful leader left in its group. After reap: unlink `log_file`, remove `session_id` from `tearing_down`, emit `terminal-released` and wake the poller (when `app` is `Some`), then drop the handle.
- A CLI that exits on its own: the reader thread, at EOF, emits `terminal-exit` and, if the handle is still pooled, takes it and runs `teardown` with an immediate deadline (reaping it, which nothing else would).
- **All 3 teardown paths drop `Mutex<TerminalState>` BEFORE waiting:**
  1. **Single-tab `terminal_close(pty_key?, session_id?)` (`async fn`):** `resolve` + `take_for_close` (inserting into `tearing_down`) under lock → drop lock → `teardown` inside `spawn_blocking(...).await` under a `TeardownBarrier` guard. Never freezes the UI main thread, and `trashSessions` awaits full exit/reap so `presence::is_locked` is `false` before `delete_session`.
  2. **`WindowEvent::Destroyed` (`lib.rs`):** `take_window(label)` under lock → drop lock → spawn teardown thread under `TeardownBarrier` guard.
  3. **`RunEvent::Exit` (`lib.rs`):** one shared 3.5 s quit deadline, `take_all()` under lock → drop lock → `teardown(handles, None, quit_deadline)` synchronously, then `TeardownBarrier::wait_until(quit_deadline)`, so closing the last window waits for any in-flight `WindowEvent::Destroyed` teardown while bounding total quit latency to 3.5 s. Measured with three `scripts/fake-agy` tabs (which exit on `SIGTERM` at once): ⌘Q quits in 0.2 s, leaving no process and no log.

## UI details (`1A` · `2B` · `3C` · `4A`) & tool adapters

### Sidebar layout budget (320 px default, 200 px min)

At default `sidebarWidth = 320 px` (`305 px` inner at `14 px` root font), `Tags` keeps its full text label (`Tags` / `Tags · N`) alongside the `3C` split button (`+ Claude ▾` / `+ Agy ▾`), `[Project + Zed]`, `[Clock]`, `[Provider]`, and `[✕]`. With typical filter combinations the bar fits on one row; when all filters + Zed + `✕` are active simultaneously at 320 px (or at narrow widths / large fonts), it wraps cleanly into two balanced rows without orphaning Zed:

1. `Sidebar.tsx:431`: tighten outer row gap `gap-1.5` → `gap-1`.
2. `3C` split button: `inline-flex shrink-0 whitespace-nowrap rounded overflow-hidden bg-[var(--color-accent)] text-white text-xs` (`px-1.5 py-1` main half + `w-px bg-white/25` divider + `px-1 py-1` caret with `ChevronDown size={11}`, `~73 px` max).
3. `Dropdown.tsx:90`: when `fullWidth`, use `className="static min-w-0"` so flex-child triggers truncate without breaking full-width menu positioning.
4. `SessionFilters.tsx`:
   - Change `[Project + Zed]` wrapper from fixed `max-w-28`/`max-w-40` to `flex items-center gap-1 flex-1 min-w-[4.5rem]` with Project trigger `w-full max-w-full truncate`, keeping Zed attached to Project across wraps.
   - Keep `Tags` as full text (`Tags` / `Tags · N`, `shrink-0 whitespace-nowrap`); tighten icon triggers (Zed, Clock, Provider, Clear `✕`) to `px-1 py-1 shrink-0` (`~23 px` each, `20 px` for `✕`).
   - Narrow `projectGroups` to sessions matching `providerFilter` (keeping any already-selected `project` pinned in the list so switching provider never strands the active filter).

### Provider-awareness across all surfaces

Add `src/lib/provider.ts` (`Provider`, `providerName`, `providerFullName`, `providerCliName`, `resumeCommand`, `workingHeading`) and `src/components/ProviderIcon.tsx`:

- **`Sidebar.tsx`:** `1A` 12 px `<ProviderIcon />` before `s.project_label`; running-dot tooltip `${providerName(s.provider)} is working in this session`; `openTabTitle` → `, ${working} working`; `3C` split button + popover label `New Agy in …` / `New Claude in …` + inline missing-`agy` notice with `Settings…` link; permanent-delete confirmation labels.
- **`SessionFilters.tsx`:** `2B` Provider `Dropdown` + `FilterMenu` (`All providers`, `Claude Code`, `Antigravity (agy)`) beside Clock; included in `anyActive` and cleared by `✕`.
- **`GlobalFind.tsx` + `lib/searchQuery.ts` + `lib/searchOptions.ts`:** Add `provider:` operator (`claude` / `agy`), legend entry, autocomplete, candidate filtering, active chip, `!!q.provider` in `isRunnable(q)` (consistent with `from:`, capped by `limit: 200`), and 12 px `<ProviderIcon />` before `s.project_label` in session headers.
- **`OpenSessionsPane.tsx`:** 11 px `<ProviderIcon />` before `s.project_label`; provider-neutral copy (`"No terminals are open."`, `"Close every idle terminal"`, `"${providerName(s.provider)} is working"`).
- **`BookmarkBrowser.tsx`, `LineageTree.tsx`, `SessionHeading.tsx`:** Prepend `<ProviderIcon />` before project label.
- **`ConfirmStopDialog.tsx` + `lib/stopPrompt.ts`:** Provider-aware heading via `workingHeading(sessions)`, 11 px `<ProviderIcon />` per row, and permanent-delete `after` copy derived from `deleteTargets` (`deletePrompt.all`).
- **`Transcript.tsx`, `CommitResultBanner.tsx`, `TabToggle.tsx`, `TerminalView.tsx`, `App.tsx`:**
  - Use `resumeCommand(provider, id)` in both `StatsPanel` and `CommitResultBanner`; omit `cache-w` in `StatsPanel` when `provider === "agy" && cache_creation === 0`.
  - The `⋯` dropdown's `"Fork from here"` takes one provider-neutral tooltip; every Agy turn forks, as every Claude turn does.
  - Provider-aware `TabToggle` tooltips, `TerminalView` `"Starting agy…"`, and `App.tsx` empty new-session card.

### Settings → Sessions (`4A`) & `config.rs` / `useConfig.tsx`

- **`crates/app/src/config.rs`:** Add `ui.default_new_provider: String` (default `"claude"`) and `sessions.agy: AgySettings` (`execution_mode: "default"`, `auto_approve: true`, `sandbox: false`, `binary_path: ""`, manual `impl Default for AgySettings` so existing `config.json` files deserialize cleanly).
- **`hooks/useConfig.tsx`:** `DeepPartial<T>` is recursive and `mergeConfig()` merges plain objects at every depth, so a change to one `sessions.agy` key keeps its siblings.
- **`Settings.tsx`:** One `Sessions` section with `Claude Code` and `Antigravity (agy)` sub-headers. Execution mode is a four-way switch, `Saved` / `Auto` / `Accept edits` / `Plan`, with a note on the precedence above. `Binary` keeps a local draft committed only on blur or `Enter` (`Esc` reverts without closing the dialog), stores `~/...` literally, and shows `check_agy_binary`'s answer (`Auto-detected: <path>`, `✓ Using <path>` + `Reset`, or the error).

### `agy` tool adapter matrix (`display.rs` & frontend `lib/`)

- **`crates/core/src/session/display.rs` (`tool_input_summary`):** Add `ask_question` and `update_steps` to `listed`; `run_workflow` to `workflow_label` (`Description` → `ScriptPath` stem → `Script`); `manage_task`, `schedule`, `swarm`, `find_by_name`, `read_resource`/`list_resources` to `named_label`; PascalCase keys and `is_path` front-truncation (`Path`, `TargetFile`, `AbsolutePath`, `DirectoryPath`) for `run_command`, `edit_file`, `write_file`, `read_file`, `view_file`, `replace_file_content`, `multi_replace_file_content`, `write_to_file`, `list_dir`, `grep_search`, `search_web`, `read_url_content`, `invoke_subagent`, `define_subagent`, `send_message`, `post_message`.
- **`lib/toolDiff.ts`:** `edit_file` (`Path`, `Target`, `Replacement`), `replace_file_content` (`TargetFile`, `TargetContent`, `ReplacementContent`), `write_file` (`Path`, `Content`), `write_to_file` (`TargetFile`, `CodeContent`), `multi_replace_file_content` (`TargetFile`, `ReplacementChunks: [{TargetContent, ReplacementContent}]`); extend `diffSources` path lookup with `Path ?? TargetFile`.
- **`lib/bashBody.ts`:** Export `isBashTool(name)` (`"Bash" | "run_command"`); read `command ?? CommandLine`; emit `#` notes for `toolSummary`, `Cwd`, `IsDaemon`, `BypassSandbox`, `NotificationTimeoutSeconds`.
- **`lib/askQuestion.ts`:** Export `isAskTool(name)` (`"AskUserQuestion" | "ask_question"`); normalize `string[]` options and `is_multi_select`; parse `agy`'s `^A(\d+):[ \t]*(.*)$` multi-line blocks (skipping `User Skipped`); upgrade `resolvePicks()` to greedily match known option labels longest-first when labels contain `", "`; recognize all-skipped `A<n>: User Skipped` in `unansweredOutcome`.
- **`lib/agentCall.ts`:** Add `"invoke_subagent"` to `isAgentTool`, export `isSendMessageTool` (`"SendMessage" | "send_message"`), support PascalCase keys (`Prompt`, `TypeName`, `Role`, `Model`, `Effort`, `Description`, `Message`, `Recipient`), accept plain-text `agy` send receipts, and extend `proseTask` to `/^(Agent|Dynamic workflow|Workflow) /`.
- **`lib/workflowCall.ts`, `lib/toolBodies.ts`, `lib/taskCalls.ts`, `lib/sessionNames.ts`, `lib/findMatches.ts`, `ToolCall.tsx`, `Transcript.tsx`:** Export `isWorkflowTool` (`"Workflow" | "run_workflow"`, Python syntax fence); route all hardcoded `"Bash"`/`"AskUserQuestion"`/`"SendMessage"` switches through helpers; add readable bodies for `define_subagent`, `manage_task`, `schedule`, `update_steps`, `post_message`, `swarm`; map `invoke_subagent` UUIDs and `run_command` background `task-<N>` IDs in `sessionNames.ts`.
- **Repo checks (`checks.toml` / `.checks-baseline.json`):** Zero raw `setTimeout`/`setInterval` (use `src/lib/time.ts`), zero direct `@tauri-apps/api/event` `.listen()` (use `src/lib/unlisten.ts`), and zero `group-hover:visible` (use `hoverRevealClass`).

## Sandbox isolation & proof harness (`agent_bridge.rs` & `scripts/`)

- **`crates/app/src/agent_bridge.rs`:** Replace unconditional `refuse_in_agent(what)` with per-provider fail-closed `refuse_in_agent_for(provider, target_path, what)`. Use a `canonicalize_with_ancestor(path)` helper (canonicalizing the nearest existing ancestor and re-appending remaining components so not-yet-created target paths or empty sandbox dirs never fail with `NotFound`). In `Mode::Agent` (`CM_AGENT=1`), allow mutation **only if all 4 hold**:
  1. That provider's sandbox env var (`CLAUDE_CONFIG_DIR` for Claude, `CCM_AGY_ROOT` for Agy) is explicitly set and non-empty.
  2. Resolved active root is not equal to, inside, or an ancestor of resolved real root (`~/.claude` or `~/.gemini/antigravity-cli` from `dirs::home_dir()`).
  3. Resolved `target_path` is strictly inside resolved active root.
  4. Resolved `target_path` is not inside resolved real root.
- **`scripts/agent-app.sh`:** `--agy-home DIR` sets `CCM_AGY_HOME` after the scrub, the only way the copy may start `agy`. Add `--agy-sandbox DIR`; scrub `CCM_AGY_ROOT`/`CCM_AGY_HOME` alongside `CLAUDE*`; when `--sandbox` is passed without `--agy-sandbox`, set `CCM_AGY_ROOT="$STATE/empty-agy"` (and symmetrically `--agy-sandbox` without `--sandbox` sets `CLAUDE_CONFIG_DIR="$STATE/empty-claude"`), keeping all existing Claude proofs 100% isolated from real `~/.gemini/antigravity-cli`.
- **`scripts/prove`:** Create `$out/$name/claude` and the Agy root at `$out/$name/home/.gemini/antigravity-cli` (passing that home as `--agy-home` and `PROOF_AGY_HOME`, so what a proof's `agy` writes is what the copy lists), support optional `# agy-fixture: <cmd>` alongside `# fixture: <cmd>`, export `PROOF_SANDBOX` and `PROOF_AGY_SANDBOX`, and launch `agent-app.sh restart --sandbox ... --agy-sandbox ...`.
- **`scripts/guided.sh`, `scripts/dev.sh` & `scripts/tests/guided_test.sh`:**
  - `guided.sh`: add `SB_AGY="$SANDBOX/agy"`, export `CCM_AGY_ROOT="$SB_AGY"`, extend `paths`/`reset`/`status`/`copy <agy-id>`.
  - `scripts/dev.sh` (`GUIDED=1`): unset all `CCM_AGY_*` env vars alongside `CLAUDE*` before `eval "$guided_env"` (preventing a parent shell's `CCM_AGY_HOME` from leaking into guided mode), and add `-z "${CCM_AGY_ROOT:-}"` to the guided completeness guard at `L16`.
  - `scripts/tests/guided_test.sh`: assert `agy=`/`CCM_AGY_ROOT` and add `nothing_writes_real_agy_root` + `copy_agy_session_into_sandbox`.
- **`scripts/fake-agy` & `scripts/proofs/agy-terminal.sh`:** a stdlib-Python stand-in for `agy` (Settings' binary override in the proof) that holds `presence/<uuid>.lock` with `flock`, starts a conversation on the first line typed by copying the fixture's `B`, appends a prompt and reply to the export per line, takes `/resume <id>`, and logs `Streaming conversation <uuid>` to its `--log-file`. The proof walks Settings, `+ New ▾` → New Agy session, the bind, the live tail, close, Restart (`--conversation`, no `--log-file`), an outside `agy`'s `external_lock` overlay and **Check again**, and a `/resume` conflict and **Switch to existing tab**.
- **`scripts/agy-fixture.sh` & `scripts/proofs/agy-parity.sh`:** Stdlib Python + `sqlite3` fixture creating Desktop App + subagent rows (must be hidden), rich session `A` (`edit_file`, DB-only Esc-canceled `run_command`, double `Created At` headers, `ask_question`, `invoke_subagent` + `SYSTEM_MESSAGE` subagent report), and disposable session `B`; mixed-provider proof growing across Increments 1B, 2, and 3 to verify `1A`/`2B`/`3C`/`4A`, rich rendering, `GlobalFind` `provider:agy`, fork past a subagent (detached under a fresh id, role kept) + `brain/` rewrite + lineage/Mark Lane + `CommitResultBanner`, permanent delete + `ConfirmStopDialog` + resurrection immunity, mixed bulk-delete copy, and zero console errors.

## Known gaps & risks

### Minor unavoidable `agy` gaps
1. **No `!cmd` Bash turns:** `agy`'s `!` shell mode is TUI-only and never written to DB or JSONL.
2. **No `bashEditDiff` on `run_command`:** Only `edit_file`/`write_file` (and legacy equivalents) emit rich diffs.
3. **`cache_creation_tokens = 0`:** Not reported separately by `agy`.
4. **No in-conversation rewound branches:** `agy` steps are strictly linear (`idx` PK).
5. **A fork's subagents are history only:** a fork past a subagent's start can't message, resume or see the effort of that subagent, which stays the source's (native `agy` refuses such forks outright).
6. **In-PTY `/new` or `/resume` inside a resumed tab:** PTY I/O, resize, theme, `OSC 7501`, and teardown keep working via `ptyKey`, while Manager and `session_to_pty` remain tied to the original UUID until closed; the newly opened conversation appears as a separate sidebar row on the next discovery poll.

### Main technical risks
- **Undocumented internal protobuf/SQLite write layouts (Increment 3):** Forking (`executor_metadata` clamping, `gen_metadata` trimming, `brain/<uuid>` rewriting across step blobs, `parent_references`) and `jetbox_summaries_proto.pb` stripping rely on internal `agy 1.5.15`/`1.5.16` formats because `agy` exposes no public fork/delete CLI or ACP RPC. Mitigated by isolating all writes to Increment 3, preserving unknown wire fields verbatim, validating required table columns and `step_format == 0` before mutation, enforcing upfront `presence::is_locked` guards, the 2026-11-25 resume checks above (cuts at a prompt and at an unanswered call, clamped executions, deleted sessions with `agy -c` still starting), and relying on `conversations/*.db` as the source of truth so any rare concurrent lost update to unlocked global caches self-heals on `agy` startup reconcile.
- **Undocumented `+ New` binding log string (Increment 2):** `pending:<nonce> → <uuid>` relies on `agy`'s `--log-file` emitting `Streaming conversation <uuid>` (`conversation_manager.go`, unchanged from 1.5.15 to 1.5.16). Backed by the fallback detector (new held `.db` in the same `cwd`, from 2 s after the first Enter) and by the bind check on a `terminal_open` external-lock collision.

## Delivery increments & verification

Each increment lands on its own branch, passes `make test` + `make proofs`, and is verified in the app before moving to the next:

1. **Increment 1A — Core Agy store/reader/status, `ccm` CLI & sandbox harness:** `Provider` (`try_from_path`, `agy_db_from_transcript`, strict `agy_root_from_db`) + `Roots` (missing-root resilient), `uuid/v5` + `rusqlite` + `libc`, `proto.rs` + `presence.rs`, left-join `store/agy/{discover,transcript}.rs` (WAL-aware `mtime`, `DefaultHasher` `dir_signature` gated on `max(db_mtime, wal_mtime)`, `parse_agy_timestamp`, pure `FileTurn`, `BROWSER_SUBAGENT`/`INVOKE_SUBAGENT` constants), orthogonal `ExternalState` in `status.rs` (`verdict()` 0-step external handling, `speaker()` without `exited_at` suppression, `Shared.external_parked_since`, cached `agy::scan_activity`, `activity::derive`, `status_file.rs`), `subagents.rs`, `search_messages` (escape-safe prefilter) / `message_previews` / `resolve_branch_messages` (single-pass), `Doc::from_rendered` + `ccm` CLI (`--agy-root`, isolated `--root`, `--print`, `view::info()`, `skills/session-read/SKILL.md`), and sandbox/fixture harness (`scripts/{agent-app.sh,prove,guided.sh,dev.sh,agy-fixture.sh}`, `scripts/tests/guided_test.sh`).
2. **Increment 1B — Read-only Tauri/React UI (`1A`/`2B`), tool adapters & read-only proof:** `MessageHitDto.tool` forwarding, `1A` `<ProviderIcon />` across all views (`Sidebar`, `OpenSessionsPane`, `BookmarkBrowser`, `GlobalFind`, `LineageTree`, `SessionHeading`, `ConfirmStopDialog`), `2B` always-shown Provider filter + full-text `Tags` wrapping budget + narrowed `Project` dropdown + `GlobalFind` `provider:`, complete `display.rs` + frontend tool adapters (`toolDiff`, `bashBody`, `askQuestion`, `agentCall`, `workflowCall`, `toolBodies`, `taskCalls`, `sessionNames`, `findMatches`), `Transcript.tsx` multi-UUID bookmark highlight & untoggle fix, read-only `scripts/proofs/agy-parity.sh`, `FEATURES.md`, and `CHANGELOG.md`.
3. **Increment 2 — Embedded `agy` terminal, `ptyKey`/`pending:<nonce>`, `3C`/`4A` UI, live tailing & teardown:** Pre-implementation check of `--mode plan` + `--dangerously-skip-permissions`; `TerminalState` `ptyKey`/`session_to_pty`/`tearing_down`, `proposedKey` + awaited `openPty()` `Reuse` repaint, single-owner `terminal-session-bound` + `viewKey`-keyed `TerminalPane` `status` + `viewKey -> sessionId` `onStatus` forwarding, `Conflict` recovery actions, non-destructive `migrateSessionMeta`, `pending:*` across `activity.rs`/`useActivity.ts`/`openSessions.ts`/`closeGuard.ts`/`App.tsx`/`dev_reload.rs` + startup-only `pending:*` cleanup in `lib.rs::setup`, `find_agy`/`check_agy_binary`, allowlisted `--mode`, `Mode::Agent`/guided spawn guard, fresh-only `0600` `--log-file` + `ESRCH` sweep + fallback bind + pending-bind check in `terminal_open`, `external_lock` overlay, `PollerWake`, `TeardownBarrier` + non-blocking parallel `SIGTERM`→`SIGKILL` with shared 3.5 s `RunEvent::Exit` deadline, `watch_agy_session` (0-step upgrade + `/rename` title sync + `ToolResultUpdate.replace` + live turn merge), `3C` split `+ New`, `4A` Settings with recursive `useConfig` merge and blur-commit `Binary override`, and manual verification in plain `make dev`.
4. **Increment 3 — Arbitrary-step Agy fork & permanent delete:** Resume checks of `USER_INPUT`/unanswered-`PLANNER_RESPONSE` cutoffs & native `/fork` layout (above); `store/agy/{fork,delete}.rs` (upfront `presence::is_locked` guard, `step_format == 0` check, `brain/<src_uuid>` boundary rewrite across `step_payload`/`task_details`/`render_info`/`error_details` + `transcript*.jsonl`, denylist `brain/` copy, `executor_metadata` clamping, `gen_metadata` trimming, `battle_mode_infos` clear, subagents detached under fresh ids, unconditional atomic-temp global-cache cleanup on delete, no `history.jsonl` mutation), `commands.rs` provider-dispatched `fork_session` (rejecting non-`None` `custom_title`) & `delete_session`, unconditional `terminal_close` in `trashSessions`, `CommitResult.provider` in `CommitResultBanner`, `ConfirmStopDialog` `deleteTargets` from `deletePrompt.all`, fulfilled-only `setTarget(null)` + `deleteError` banner + optional metadata prune, `agent_bridge::refuse_in_agent_for` with `canonicalize_with_ancestor`, `scripts/ui click --mods` (⌘-click picks for the mixed-selection step), and Increment 3 assertions in `scripts/proofs/agy-parity.sh`.
