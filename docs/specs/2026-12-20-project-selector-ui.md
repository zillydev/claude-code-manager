# Project selector, workspace actions, lazy `+ New`, and auto-naming

## Problem

Deriving projects from session `cwd` basenames splits worktrees, drops labels on rename or archive, cannot group features under repos or spaces, and forces manual folder creation before starting new work. Backing the desktop selector, `+ New`, and session labels with `<config-dir>/projects.json` and `<config-dir>/todos.json` gives the app a recency-ordered space-and-repo tree, lightweight inline workspace management, lazy UUID workspace creation with optional space scaffolding, and automatic workspace naming from the first AI title.

## Non-goals

- Workspace promotion or re-categorization UI (`set-kind` and parent rewiring stay CLI/agent-driven).
- Showing `kb` projects or direct base-repo sessions anywhere in the selector, `+ New`, or session list.
- Manual project pinning, custom ordering, or todo management views beyond the inline archive refusal card.
- Skill, `AGENTS.md`, `FEATURES.md`, `CHANGELOG.md`, or `proj`/`feat` harness wrapper edits.

## Architecture & crate boundaries

- **`crates/core`:** Owns `projects.json` and `todos.json` on-disk schema, locking (`projects.json.lock` before `todos.json.lock`), and validation. `ProjectStore` exposes structured archive results (`ArchiveResult::Archived | Blocked(Vec<ArchiveBlocker>)`) over the existing locked `TodoStore` guard, cross-project unique-alias validation for UI alias edits, and safe fresh-workspace discard (removes the registry entry and empty directory under lock, or archives if non-empty or if open todos or child projects still point at it).
- **`ccm-domain` (Rune-free):** Adds `backend::projects` defining serializable `ProjectsDoc { spaces, projects, error }`, `SpaceView`, `ProjectRecord`, `ProjectKind`, `ArchiveBlocker`, `WorkspacePrep`, `ScaffoldOutcome`, `ProjectsCommand`, `ProjectActionOutcome`, `Command::Projects(ProjectsCommand)`, `Event::Projects(ProjectsDoc)`, and `Event::ProjectAction { ask, outcome }`. Adds wire capability `wire::PROJECTS` to `desktop_capabilities()`.
- **`ccm-core` (Rune-free, sole bridge to `crates/core`):** Holds `ProjectStore` at `ConfigDir::projects_json()`, delegates all registry reads/mutations to `crates/core`, checks `projects.json` metadata signature (`mtime`, `len`, `ino`) in `poller.rs` to broadcast `Event::Projects` on external CLI edits, runs space `scaffold` hooks off the worker thread (`off_worker`, 60s timeout), and performs auto-naming on first AI title. `MultiBackend` routes `Command::Projects` to `MachineId::Local` (`EngineClient` requires `local_preferences` and dispatches on the worker); remote machines keep folder-based `Browse <remote>…` and `Other`.
- **`ccm-ui`:** Reads `ProjectsDoc` from `CatalogData`, never imports `crates/core`, maps local session `cwd`s by canonical longest-prefix match against registered projects, and renders the selector popover, inline actions, lazy start screen, and project labels.

## Data & `scaffold` contract

`projects.json` stays `version: 1` with backward-compatible optional fields on `spaces.<name>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`):

```json
{
  "spaces": {
    "personal": { "root": "/abs/Personal", "repos_dir": "/abs/Personal/repos", "workspaces_dir": "/abs/Personal/w", "scaffold": ["proj", "scaffold", "{path}"], "default_kind": "spike", "group_by_repo": true }
  }
}
```

- **`scaffold: Option<Vec<String>>`:** Non-empty argv array (`argv[0]` non-empty, no control chars or NULs). Tokens substitute `{id}`, `{path}`, `{space}`, `{kind}`; the child process runs with `cwd = <workspace-path>`, inherits login env, and receives `CCM_WORKSPACE_ID`, `CCM_WORKSPACE_PATH`, `CCM_SPACE`, `CCM_WORKSPACE_KIND`, `CCM_PARENT_IDS`, and `CCM_PARENT_PATHS` (one parent per line, both in the same order), plus `CLAUDE_CODE_MANAGER_CONFIG_DIR` so a nested `ccm project` reaches the same registry. Stdout and stderr are captured together (the last 64 KiB) for the failure banner.
- **Space layout defaults:** `default_kind` (`spike | case | feature`) defaults to `case` for `acme` and `spike` otherwise; `group_by_repo` defaults to `true` for `personal` and `false` for `acme` (spaces without `group_by_repo` omit `repo` rows when `false`). `ccm project space set <space> --root <dir>` adds optional `[--scaffold <arg>... | --clear-scaffold] [--default-kind <kind>] [--group-by-repo <bool>]` while preserving omitted optional fields on upsert (custom `repos_dir`/`workspaces_dir` included, unless `--root` changes).
- **Filter persistence (`ui.defaultProject` in `config.json`):** `ProjectPick` supports `Space(String)` (`space:<name>`), `Project(String)` (`project:<uuid>`), `Other { space: Option<String> }` (`other` / `other:<space>`), and `Dir(Folder)` (`dir:<path>` / `dir@<machine>:<path>`), while still reading legacy `name:<label>` values. `Settings -> Default project` reuses the registry-backed space/repo/workspace choices.
- **Malformed `projects.json`:** Never overwritten; `ProjectsDoc.error` carries the parse/validation error so the selector surfaces a non-fatal warning and falls back to folder rows.

## Selector & inline actions UX

- **Chrome & tokens (`ccm-ui/src/tokens/mod.rs`):** The project popover is `360px` wide (`MENU_MAX_W`), anchored `4px` under the filter row, with a taller scroll cap (`32em`, clamped to viewport height via `anchored_fit`) than standard filter menus. `PICKER_MAX_W` (`140`) caps the project label.
- **Top bar & browse-only space pills:** Left side shows `All` followed by configured space pills (`Personal`, `Acme`, display-capitalized); right side shows the `Archived` toggle pill (always resets OFF on reopen). Single-clicking a space pill or pressing `Tab`/`⇧Tab` scopes the popover without changing the sidebar filter and highlights the top `All of <Space>` row (`Enter` or click applies `ProjectPick::Space`; double-clicking a space pill applies immediately). Search field directly beneath matches `name`, `aliases`, and `path` case-insensitively.
- **Fixed sections & recency ordering:** Under `All`, section headers include the space (`PERSONAL · PROJECTS`, `PERSONAL · SPIKES`, `ACME · FEATURES`, `ACME · CASES`); under a space pill, headers drop the space prefix. Repo-grouped spaces come before flat ones, then by name; every list orders by newest session recency (ties by `created_at` desc):
  - **Repo-grouped spaces (`Personal`):** `Projects` lists `kind: "repo"` rows ordered by newest child-workspace session, showing aggregate `N sessions · <ago>` and a left chevron (`▾`/`▸`, `→`/`←`) toggling child `feature` rows on a vertical tree guide. Picking a repo filters to sessions in its child workspaces, never direct base-repo sessions. A feature goes away with its repos: once every parent repo is archived it shows only with `Archived` on, dimmed under them, its own `archived` flag untouched, so unarchiving a repo brings its features back. One active parent repo keeps it listed there. `Spikes` lists `kind: "spike"` workspaces.
  - **Flat spaces (`Acme`):** `kind: "repo"` rows are omitted; shows `Features` and `Cases` directly.
  - **No `kb` or base-repo sessions:** `kind: "kb"` and exact `kind: "repo"` paths never appear in the selector, `+ New`, repo roll-ups, `Other`, or the session list. An unregistered folder below a repo (a worktree) is a stray in `Other`.
  - **Row layout:** Labels start beside the chevron column, a child row's one `sm` step in, and the picked row's check follows its label. A long label or alias truncates before the check or the timestamp does; an inline edit's field starts where the label does.
  - **Untitled & `Other`:** Workspaces with `name == ""` render in italics (*New feature*, *New spike*, *New case*). Active sessions show the status dot beside the timestamp. `Other` sits collapsed and muted at the bottom for unregistered/stray `cwd`s (and remote folders), expanding into individual recency-sorted folders with no `⋯` actions.
- **Footer legend:** `↑↓ move  ↵ pick  ⇥ space  ⌘K actions  ⌘⇧A archived  esc close` (`⌘K` opens the highlighted row's `⋯` menu inside the popover). One line at the default text size; larger text wraps it between hints.
- **Row actions (`⋯`, registered projects only):** Hover swaps the timestamp for `⋯`, which also stays while an edit is open on its row; a highlighted or picked row at rest shows its timestamp, and `⌘K` opens its actions without the pointer. `⋯` opens a 3-item menu: **Rename**, **Edit aliases**, **Archive** / **Unarchive**.
  - **Rename:** Zero-button inline input replacing the row (`↵ save`, `esc cancel`; empty or unchanged is a no-op). Subtext notes `Keeps <old> as an alias` (when named) or `A name you type is never replaced by the AI title` (when untitled).
  - **Edit aliases:** Inline chip input beneath the row (`↵` adds, `×` or `⌫` on empty removes, `esc` closes) with path-immutability note (`Folder stays <path>`). Adding an alias owned case-insensitively by another project's `name` or `aliases` is refused inline in red under the field.
  - **Archive / Unarchive:** Zero-todo archive (and any `repo` archive, which never refuses) completes immediately and shows an `Archived <name>   Undo` footer strip while the popover stays open. Open workspace-todo refusal expands an inline warning card listing every blocking `[<id>] <title>`, `ccm todo done <id> · ccm todo move <id> <project>` guidance, default `Keep workspace`, and outlined red `Archive anyway` (`force: true`, noting todos remain open and claims become stale).
- **Shortcuts:** `⌘P` shows the Sessions tab and opens the selector, or closes it, dropping an open edit, and closes whatever popover the dock has open; a dialog or the keys sheet keeps the keyboard. In the open selector `⌘⇧A` toggles `Archived`.
- **Open edits:** An inline edit belongs to its project's row: the highlight follows that row when sessions or `⌘⇧A` move it, and the edit closes when the row goes. A refusal that arrives once its row is out of the popover opens nothing.
- **Archived visibility:** With `Archived` ON, archived rows appear in place under their parent repo or section, dimmed, after active rows (`archived <ago>`). With `Archived` OFF and a non-empty search query, archived matches, features put away with their repos among them, fold into `▸ N archived matches` at the bottom (auto-expanding on 0 active matches); alias matches show an inline `alias <hit>` badge.

## Lazy `+ New`, scaffold failure & auto-naming

- **Single `+ New` button:** Preserves the single accent `+ New` trigger in `views/sessions/filters.rs` and deferred provider selection in the start screen's model picker panel (`views/chat/model.rs`).
- **Context-sensitive click behavior:**
  - Active runnable workspace (`feature`, `spike`, `case`) or single stray `Dir(Folder)` -> 1-click opens the standard start screen (`Command::NewSession`).
  - Archived workspace, or a feature put away with its repos -> opens a read-only notice naming the archived project, with an inline `Unarchive` button (nothing starts there).
  - Typed or chosen folder that the list hides -> a base repo in a repo-grouped space opens that repo's lazy start screen; a `kb`, an archived repo or a repo in a flat space is refused with a notice. The popover offers no `Start in` row for any of them.
  - Repo (`Claude Manager`) -> 1-click opens a lazy start screen (`New feature in Claude Manager`, path preview `<workspaces_dir>/<uuid> created on first send`, parent repo badge, optional `scaffold` hint, recent sessions across child features).
  - Space (`Personal` / `Acme`) -> 1-click opens a lazy start screen (`New spike in Personal` / `New case in Acme`).
  - Unfiltered (`All`) or grouped `Other` -> opens the `+ New` popover with search, `NEW WORKSPACE` quick-create per space (`+ New spike in Personal`, `+ New case in Acme`, plus dynamic `+ New feature in <Repo>` when the query matches a grouped repo), `RECENT WORKSPACES` (runnable workspaces not put away, by recency), `Other folder…`, and existing remote `Browse <remote>…` entries.
- **Selector in the title:** The place a start screen's title names is the sidebar's selector, button and popover (`Menu::Place` and `Menu::Project` share `picker`), checked on where the session goes. A pick moves the screen there and never touches the sidebar's filter: a space or a repo to a new workspace, a workspace or a stray folder to its folder. `All spaces` is not listed, `Other` unfolds, and an archived pick shows the `Unarchive` notice. The prompt, its images and a model chosen there move along; a draft already waiting at the place picked keeps its own seat or folder key, and an empty box shows it. Until a picked folder's session exists the old screen stays and refuses to send, and the last pick wins. An automation's screen and one whose send is under way only name the place.
- **Lazy creation sequence (on first send only):** Never creates `w/<uuid>/` before first send; persists composer drafts under a target-scoped key (`lazy:<space>:<kind>[:<parent>]`) and keeps draft text and attachments in the composer until send succeeds or the screen is left:
  1. `CreateWorkspace` mints `w/<uuid>/` (`name: ""`, `parents: [repo]` if under a repo) under `projects.json.lock`. If directory/registry creation fails, nothing exists on disk; a 2-action banner (`Try again`, `Copy error`) appears above the composer with the draft preserved.
  2. If `spaces.<space>.scaffold` is configured, runs the hook in `w/<uuid>/`. If the hook fails, `w/<uuid>/` stays registered as untitled, nothing is sent, the draft stays in the composer, and a **4-action scaffold banner** appears above the composer with exit status and stderr summary: **Retry hook** (re-runs in the same `w/<uuid>/`, then sends on success), **Send without scaffold** (proceeds to spawn session immediately), **Show output** (toggles captured stdout/stderr), and **Discard workspace** (removes empty `w/<uuid>/` + registry entry, or archives if non-empty, restoring the pre-creation lazy screen with the draft intact).
  3. Once ready, sends `Command::NewSession { cwd }` -> `SetProvider` + `ChatCommand::Send`, clears the draft, and opens the live session. A pressed Send completes without its window: leaving the lazy screen, or closing the window, lets the prompt, its images and its tab go on to the session, and the window stays where it went. One send per target runs at a time across windows. A failure while no window shows the screen also raises a notice, and the screen comes back with its banner, text and images. Quitting first stops the send, and the next launch has the draft without its images. A repo archived while its lazy screen is open refuses the send with the `Unarchive` notice and keeps the draft. From step 2 on, the heading names the real folder in place of `<uuid>`.
- **Auto-naming:** `claude/translator/answers.rs` emits `ChatEvent::Named { name }` when `generate_session_title` returns a title (matching Codex's `ChatEvent::Named`), and discovery tags generated titles (`has_generated_title` on `SessionSummary`/`SessionRow`, covering Agy's `conversation_summaries.db` title and outside Claude `ai-title` writes without ever firing on raw `latest_prompt` fallbacks). On the first generated title for any session whose canonical `cwd` maps to an active untitled workspace (`name == ""`), `ccm-core` re-checks `name.is_empty()` under `projects.json.lock`, sets `name` (`keep_alias: false`), and broadcasts `Event::Projects`. Non-empty names are never overwritten.

## Labels & `Open in Zed`

- **All-accent labels:** Sidebar session rows and the main session header render the full project label in accent ink (`t.p.accent`). Unfiltered labels show `<Repo> · <Workspace>` for features under a repo-grouped parent, `<Workspace>` for flat named workspaces, `<Space> · New spike` / `<Space> · New case` for untitled parentless workspaces (untitled segment italic), and folder basename for unregistered paths.
- **Prefix dropping:** Filtered on a `Space`, drop `<Space> · ` (keep `<Repo> · `). Filtered on a `Repo` or one of its child `Feature`s, drop `<Repo> · ` in **both** sidebar session rows and the main session header.
- **`Open in Zed`:** Lives in the session header, not beside the project trigger, and follows the open session rather than the filter (`ccm-ui/src/state/zed.rs`): its workspace's root, active or archived, with a `▾` listing the worktrees of an active one, or its own folder outside a workspace.

## State & invariants

| Area | Condition | Result |
|---|---|---|
| Crate boundary | `ccm-domain`, `ccm-core`, `ccm-ui` | `ccm-domain`/`ccm-core` Rune-free; only `ccm-core` imports `crates/core` |
| Lock order | Archive with open-todo check | `projects.json.lock` acquired before `todos.json.lock`; never reversed |
| Hidden kinds | `kb` or exact `repo` `cwd` | Omitted from selector, `+ New`, repo roll-ups, `Other`, and session list |
| Space pills | Single click / `Tab` vs double click / `Enter` on `All of <Space>` | Single scopes popover only; double or `Enter` applies `ProjectPick::Space` |
| Archive guard | Runnable workspace with open todos vs `repo` | Runnable expands inline blockers (`Keep` default, `Archive anyway` forces); `repo` never refuses |
| Alias uniqueness | Adding an alias owned by another project (case-insensitive) | Refused inline in red under chip field; `projects.json` unchanged |
| Lazy `+ New` | Opening lazy start screen vs first send failure | No dir/registry write before first send; draft & attachments preserved on create or scaffold failure |
| Scaffold retry | `Retry hook` vs `Discard workspace` | `Retry hook` reuses existing `w/<uuid>/`; `Discard` deletes empty dir+entry (or archives non-empty), keeps draft |
| Auto-naming | First AI title arrives (Claude, Agy, Codex) | Sets `name` under lock iff `name == ""` and `!archived`; manual/existing names never overwritten |
| Labels & Zed | Filtered on `Repo`/`Feature` vs `Space`/`Other` | Drops `<Repo> · ` in rows + header; `Open in Zed` follows the open session, whatever the filter |

## Verification

- **Unit & integration tests:** `crates/core` (`scaffold`/`default_kind`/`group_by_repo` schema + CLI `space set`, structured archive blockers, unique-alias check, empty discard); `ccm-core` (poller signature reload of `projects.json`, Claude/Agy/Codex auto-naming race vs manual rename, scaffold execution + stderr cap + retry/discard, `wire::PROJECTS` capability gating); `ccm-ui` (popover sections/recency/browse-only pills/folded archived search, inline rename/alias/archive refusal/undo, lazy `+ New` state transitions, prefix-dropped labels, `Open in Zed` visibility). All tests isolate state in `TempDir`.
- **Visual snaps:** Add headless Rune snapshot cases in `ccm-ui/tests/offline/pictures/` covering selector (`All` + `Personal` + space-filtered), inline actions (menu, rename, aliases, archive refusal, archived on + folded search), and `+ New`/labels/scaffold-failure; compare 2× crops against `screenshots/project-selector-ui/fable-{1,2,3}-*.png`.
- **Gates:** `make test` (root crates, `scripts/tests/spec_hygiene_test.sh`, `make test-client` including `check-structure.sh`) and `make perf` (list/filter/row rendering).
