# UUID project registry (`projects.json`), `ccm project` CLI, and spawn cwd guard

## Problem

Workspace folders named after human labels break session continuity whenever renamed or archived (`_archive/` moves orphan Claude Code's cwd-scoped `--resume`, Codex's cwd index, Agy's workspace URIs, and git worktrees), and agents occasionally spawn sessions inside subdirectories or base repo checkouts. A single registry at `<config-dir>/projects.json`, owned by `crates/core` and exposed via `ccm project`, decouples immutable on-disk paths from mutable human names, aliases, parent links, and archive state, while deterministically gating `ccm session spawn`.

## Non-goals

- Project selector UI redesign, app backend integration of `ProjectStore`, workspace promotion (`case`/`spike` to `repo`), and auto-naming from AI titles.
- Centralized todo store (`todos.json` / `ccm todo`).
- `proj` and `feat` adoption and migration of existing on-disk folders.

## Layout, spaces & config dir

Top-level spaces (`personal`, `acme`, etc.) share one symmetric directory layout:

```text
<space-root>/
  repos/<name>/        # Base git checkouts (including the harnesses); kind = "repo", never a session cwd
  kb/                  # Shared space KB at root; registered as kind = "kb"
  w/<uuidv7>/          # Runnable workspaces (feature, spike, case); never moved or deleted
```

- **Shared config-dir resolution:** `crates/core/src/store/paths.rs` owns `CONFIG_DIR_VAR` (`CLAUDE_CODE_MANAGER_CONFIG_DIR`), `config_dir_from(env)`, `default_config_dir()`, and `projects_json(config_dir)`: first non-empty of `$CLAUDE_CODE_MANAGER_CONFIG_DIR`, `$XDG_CONFIG_HOME/claude-code-manager`, `$HOME/.config/claude-code-manager`, falling back to `./.config/claude-code-manager`. `client/crates/ccm-core/src/persist.rs` delegates `ConfigDir::resolve` to `config_dir_from` and exposes `ConfigDir::projects_json(&self)` (keeping `crates/cli`, `crates/orch`, and `ccm-core` on the exact same file without wiring `ProjectStore` into the desktop backend).
- **Canonicalization:** Existing directories use `fs::canonicalize` (eliminating macOS `/var` vs `/private/var` and symlink drift). Not-yet-created paths (`--repos-dir`, `--workspaces-dir`) canonicalize the deepest existing ancestor after `std::path::absolute` and append the remaining normalized components.
- **`space set`:** Space names match `^[a-z0-9][a-z0-9_-]{0,63}$`. `--root <dir>` must be an existing directory; `--repos-dir` defaults to `<canonical_root>/repos` and `--workspaces-dir` defaults to `<canonical_root>/w`. Neither `repos_dir` nor `workspaces_dir` may be an existing non-directory file, equal each other, or nest inside each other (within or across spaces). `space set` upserts `spaces.<name>` while preserving `projects`.

## Store & schema (`crates/core/src/projects/`)

- **Locking & durability:** Mutations take an in-process per-path mutex and an exclusive `flock` on `<config-dir>/projects.json.lock` (retrying `EINTR`; failing to lock is a hard error, never an unlocked write), then write via `<config-dir>/projects.json.<pid>.<seq>.tmp` + `sync_data()` + atomic `rename` (unlinking the temp file on pre-rename failure). Lock files remain in place.
- **Missing vs malformed:** `ErrorKind::NotFound` reads as an empty v1 document without creating the file. Malformed JSON, unsupported `version != 1`, or any non-`NotFound` I/O error returns a hard error on both reads and writes and never overwrites or renames `projects.json`.
- **UUIDs:** `crates/core/Cargo.toml` enables the `v7` feature on `uuid` so created and registered project IDs are RFC 9562 UUIDv7 strings (`Uuid::now_v7()`, lowercase hyphenated).

```json
{
  "version": 1,
  "spaces": {
    "personal": { "root": "/abs/Personal", "repos_dir": "/abs/Personal/repos", "workspaces_dir": "/abs/Personal/w" }
  },
  "projects": {
    "019b1234-5678-7abc-8def-0123456789ab": {
      "space": "personal",
      "kind": "feature",
      "path": "/abs/Personal/w/019b1234-5678-7abc-8def-0123456789ab",
      "name": "UUID Projects",
      "aliases": ["uuid-projects"],
      "archived": false,
      "created_at": "2026-12-20T04:00:00Z",
      "parents": ["019b1234-0000-7abc-8def-012345678900"],
      "meta": { "repos": [{ "repo": "claude-manager", "branch": "uuid-projects" }] }
    }
  }
}
```

- **`ProjectKind`:** `repo` (non-runnable base checkout), `feature`, `spike`, `case`, `kb`. Runnable kinds are `{feature, spike, case, kb}`; workspace kinds are `{feature, spike, case}`.
- **Repository boundaries** apply across all spaces and archive states. A runnable project's canonical path must never equal or descend from a configured `repos_dir` or a registered `repo` path. The store checks path components with `Path::starts_with` on load and before every write, including `create`, either registration order and `space set` upserts. Conflicts identify the affected projects and leave the registry untouched.
- **Field invariants:** `path` is canonicalized and globally unique across `projects`. `name` is trimmed and rejects control chars (`""` allowed on `create`/`register` when untitled; `rename` requires non-empty `<new-name>`). `aliases` trims entries, rejects empty/control chars, and deduplicates case-insensitively (preserving first spelling). `created_at` and optional `archived_at` (omitted when `archived == false`) are RFC 3339 UTC strings. `parents` (omitted on disk when empty) holds unique existing project UUIDs with no self-links and no transitive cycles (DAG). `meta` (omitted on disk when empty) is `BTreeMap<String, serde_json::Value>` with non-empty control-char-free keys.
- **`create` ordering & rollback:** Under `flock`: load and validate `projects.json`; validate `kind ∈ {feature, spike, case}`, existing `space`, all `--parent` refs, alias strings, and `--unique-alias` uniqueness (checked case-insensitively against every active and archived project's `name` and `aliases`, failing with the colliding project ID); mint UUIDv7; `create_dir_all(workspaces_dir)` then `create_dir(workspaces_dir/<uuid>)` (rejects pre-existing dir); canonicalize path and verify path uniqueness; atomically write `projects.json`. If any step after `create_dir` fails, remove the empty directory before returning the error.
- **`register`** requires an existing space and directory under `flock`. A duplicate canonical path reports the existing project ID. `--unique-alias` and `--parent` follow the rules for `create`. With `--archived`, the project starts archived with `archived_at` set to the creation time.
- **Mutation semantics:** `rename` appends the prior non-empty `name` to `aliases` unless `--no-keep-alias` is passed or the new name matches case-insensitively. `set-kind` allows transitions only among `{feature, spike, case}` and rejects transitions from or to `repo` or `kb`. `alias add` and `parent add` are idempotent; `alias rm`, `parent rm`, and `meta rm` validate presence before mutating and fail if any target is absent. `archive` and `unarchive` are idempotent (`archive` preserves an existing `archived_at`).

## Resolution rules (`resolve`)

Every `<query>` / `<ref>` (with optional `--space` and `--kind` filters applied across all tiers) resolves against both active and archived projects (so `unarchive`, `get`, `path`, `rename`, and `--parent` reach archived entries). Empty or whitespace-only queries fail.

1. **Exact UUID:** Case-insensitive match on project `id`.
2. **Canonical path:** When `<query>` resolves to an existing path (via `fs::canonicalize`), match the project with the exact canonical `path` or longest containing `path` on path-component boundaries (`Path::starts_with`).
3. **Exact name or alias:** Case-insensitive exact match on `name` or any entry in `aliases`.
4. **Substring:** Case-insensitive substring match on `name` or any entry in `aliases` (only when Tiers 1–3 return zero matches).

In Tiers 3 and 4, a single match (active or archived) succeeds; if multiple projects match and **exactly one is active**, the active project wins; otherwise resolution fails with an ambiguity error listing every matching `id`, `space`, `kind`, `name`, and `archived` state. Omitting `<ref>` on `get` or `path` resolves `$PWD` via Tier 2 only.

## CLI surface (`crates/cli`, `ccm project ...`)

`Command::Project` dispatches before session `roots_from(...)` so `ccm project` operates without `$HOME` or provider roots. All subcommands resolve `<config-dir>` via `paths::default_config_dir()`.

```text
ccm project space set <space> --root <dir> [--repos-dir <dir>] [--workspaces-dir <dir>] [--json]
ccm project space ls [--json]

ccm project create --space <space> --kind <feature|spike|case> [--name <name>] [--alias <a>]... [--unique-alias <a>]... [--parent <ref>]... [--json]
ccm project register <path> --space <space> --kind <kind> [--name <name>] [--alias <a>]... [--unique-alias <a>]... [--parent <ref>]... [--archived] [--json]

ccm project ls [--space <space>] [--kind <kind>] [--parent <ref>] [--archived | --all] [--json]
ccm project get [<ref>] [--json]
ccm project path [<ref>]
ccm project resolve <query> [--space <space>] [--kind <kind>] [--json]

ccm project rename <ref> <new-name> [--no-keep-alias] [--json]
ccm project alias add|rm <ref> <alias>... [--json]
ccm project parent add|rm <ref> <parent-ref> [--json]
ccm project set-kind <ref> <kind> [--json]
ccm project archive <ref> [--json]
ccm project unarchive <ref> [--json]
ccm project meta set <ref> <key> <json-value> [--json]
ccm project meta rm <ref> <key> [--json]
```

- **JSON output & exit codes:** Single-project `--json` commands print a `ProjectView` object (`id`, `space`, `kind`, `path`, `name`, `aliases`, `archived`, optional `archived_at`, `created_at`, `parents`, `meta` — with `aliases`/`parents` always arrays and `meta` always an object). `ls --json` prints a JSON array of `ProjectView` sorted by `id` descending (newest UUIDv7 first); default `ls` shows active only, `--archived` shows archived only, `--all` shows both (`--archived` conflicts with `--all`), and `--parent <ref>` resolves `<ref>` globally and filters to direct children. `space set --json` prints `{"name","root","repos_dir","workspaces_dir"}` and `space ls --json` prints a name-sorted array of those objects. Plain stdout prints `<id>` for `create`/`register`/`resolve` and canonical `<path>` for `path`. Exit codes: `0` success, `1` error (with `--json`, writes `{"type":"error","message":"...","code":1}` to stdout; without `--json`, writes to stderr), `2` clap usage error.

## Spawn cwd guard (`crates/cli/src/live/input.rs`)

`ccm session spawn` accepts `--allow-unregistered` and passes `&cfg.config_dir` from `crates/cli/src/live/mod.rs` into `check_spawn_cwd(&cwd, &cfg.config_dir, allow_worktree, allow_unregistered)` (keeping `input.rs` free of env lookups per `checks.toml`'s `orch-runtime-dir` rule). `cwd` is canonicalized before checking:

| `projects.json` state | Canonical `--cwd` | Flags | Result |
|---|---|---|---|
| Malformed JSON, unsupported version, invalid registry (including repository boundary conflicts) or I/O error | Any | Any | **Refused** with the store error |
| Missing file or `spaces` empty | Any | `--allow-worktree` | Runs `linked_worktree` guard |
| `spaces` non-empty | Exact `path` of active runnable project (`feature`, `spike`, `case`, `kb`) | Any | **Allowed** |
| `spaces` non-empty | Exact `path` of archived runnable project | Any | **Refused**; names `ccm project unarchive <id>` |
| `spaces` non-empty | Registered `kind: "repo"` (exact or subdir) or equal to / inside any space's `repos_dir` | Any | **Refused**; base repos are not runnable, directs caller to a `w/<uuid>` workspace |
| `spaces` non-empty | Strict subdir of a registered runnable project (e.g. `w/<uuid>/worktrees/<repo>`) | Any | **Refused**; names `--cwd <workspace-path>` (and `unarchive <id>` if archived) |
| `spaces` non-empty | Unregistered path (outside registered projects and `repos_dir`) | Default | **Refused**; directs caller to a registered workspace or `--allow-unregistered` |
| `spaces` non-empty | Unregistered path | `--allow-unregistered` | Runs `linked_worktree` guard (still requires `--allow-worktree` inside a linked worktree) |

## Invariants & verification

- Production `src/` never calls `.unwrap()` or `.expect()`; `ccm-domain` and `ccm-core` remain Rune-free (`check-structure.sh`).
- Every test isolates `projects.json` and space directories inside `TempDir`; no test touches `$HOME` or `~/.config`.
- Unit and integration tests cover: shared `config_dir_from` parity between `crates/core` and `ccm-core`, macOS symlink/canonicalization parity, UUIDv7 creation + `mkdir` + rollback on write error, duplicate path and `--unique-alias` rejection under `flock`, malformed JSON and unsupported version refusal without overwrite, `space set` validation and overlap checks, `set-kind` transition rules, `parents` DAG cycle/self/missing checks, `resolve` 4-tier precedence + active-over-archived tie-breaking + ambiguity errors, `rename` alias retention, `meta set|rm`, `--json` shapes and error envelopes, and every row of the `check_spawn_cwd` table.
- Gates: `make test` (root workspace crates, `scripts/tests/spec_hygiene_test.sh`, and `make test-client`).
