# Workspaces and repos

Part 1 of 2. [Harness, kb and guards](2026-12-23-harness-kb-guards.md) covers what a space supplies, the kb, rules delivery and guards.

## Problem

Sessions are tied to the folder they start in, so work named after a mutable label loses its sessions on rename or archive. The logic that creates, archives and restores work lives in two Python tools (`proj`, `feat`) that the desktop app cannot call, so its **New** makes empty folders and its **Archive** leaves worktrees behind. Moving work from a case or spike to a feature also costs a new folder and a new session.

One implementation in `crates/core` serves both `ccm` and the app: a workspace is a permanent folder, and repos are opened inside it. [Workspace types](2026-12-25-workspace-types.md) covers features, cases and spikes.

## Non-goals

- Migrating existing folders, sessions, todos and clones.
- `ccm sessions --project` matching workspace and repo names.
- Workspaces on remote machines, which keep folder-based browsing.
- Opening PRs or creating GitHub repos: agents use `git` and `gh`.

## Builds on

The branch stacks on `project-selector-ui`. From the `uuid-projects`, `ccm-todo` and `project-selector-ui` specs of 2026-12-20 it keeps the locked atomic JSON store, UUIDv7 IDs, name resolution, spawn cwd guard, todo store, picker, lazy **+ New** and auto-naming. This spec replaces their `parents`, `meta`, `scaffold`, `default_kind` and `group_by_repo`. The format has no released version, so `version` stays 1 and nothing converts old files.

## Layout

```text
<space root>/
  repos/<uuidv7>/              main copy of a repo; only merged into and installed from
  w/<uuidv7>/                  workspace; never moved or renamed
    AGENTS.md  notes/  scratch/  …      from the harness template
    worktrees/<dir>/           a repo this work changes, on its own branch
    read/<name>@<short sha>/   a repo this work only reads, detached at one commit
```

## Registry (`<config-dir>/registry.json`)

```json
{
  "version": 1,
  "spaces": { "acme": { "root": "/abs/Acme", "harness": "<repo id>", "kb": "<repo id>" } },
  "repos": {
    "<id>": { "space": "acme", "name": "switchboard", "aliases": ["old-inbox"], "github_id": "R_kgDO…", "url": "git@github.com:…", "created_at": "…", "archived_at": null }
  },
  "workspaces": {
    "<id>": { "space": "acme", "kind": "feature", "path": "/abs/Acme/w/<id>", "name": "Retry webhook delivery", "aliases": ["API-534"], "created_at": "…", "archived_at": null,
      "linked_repo": "<repo id>", "repos": [{ "repo": "<repo id>", "dir": "deploy-config", "branch": null }], "landed_repos": ["<repo id>"] }
  }
}
```

- `workspaces.*.linked_repo` is the one repo a workspace is listed under. Absent, it stands alone. It names a repo of the workspace's space, never the kb. Only `create`, `link`, `unlink` and `set-kind` write it, so `ccm repo add`, `rm` and `land` never move a workspace.
- `workspaces.*.repos` lists the open worktrees of an active workspace, each a repo and its folder under `worktrees/`. On an archived one it lists the worktrees to restore, each with the `branch` that `archive` recorded. `landed_repos` lists, once each and never the kb, the repos the work is done with. `land` writes it, as do `archive`, `unarchive` and `ccm space sync` for an entry of `repos` with nothing to open or restore. It is left out when empty. `--repo` filters, `ls` text, `repo_names` and the app's `in:` cover both lists; the app's Open in Zed offers only `repos`.
- Names are labels. A workspace alias is unique case-insensitively across a space's workspace `name`s and `aliases`, and a clash names the holder. A repo's name and aliases are unique across its space's repos.
- `<ref>` resolves by full ID, then containing path, then full name or alias (case-insensitive). One active exact match beats archived ones. Only a workspace name allows a case-insensitive substring, and only when exactly one name matches. Repo references and aliases require full matches. Ambiguity lists candidates and misses suggest nearby names and aliases. No `<ref>` means the workspace containing `$PWD`. These rules include todo targets. `ls` text filters still search substrings.
- Lock order is `registry.json.lock`, then `todos.json.lock`. A repo's own lock (`repos/<id>.lock`) is taken before both and held across its git operations; a command that needs several takes them in ID order.

## Commands

```text
ccm workspace create [--space <space>] [--name <name>] [--alias <a>]... [--repo <repo>]
ccm workspace link <repo> [<ref>]
ccm workspace unlink [<ref>]
ccm workspace ls [<text>] [--space <space>] [--archived]
ccm workspace get [<ref>] [--path]
ccm workspace rename <ref> <name>
ccm workspace alias add|rm <ref> <alias>...
ccm workspace archive [<ref>] [--force]
ccm workspace unarchive <ref>

ccm repo ls [<text>] [--path]
ccm repo read <repo>
ccm repo add <repo> [--as <dir>] [--branch <branch>]
ccm repo land <dir> -m <message>
ccm repo rm <dir>
ccm repo archive <repo>
ccm repo unarchive <repo>
```

Every command takes `--json` and keeps the existing exit codes and error envelope. `repo` commands act on the workspace containing `$PWD`; `repo ls`, `archive` and `unarchive` need only its space. `create` takes the space from `$PWD` and requires `--space` outside every space.

### Workspaces

- **`create`** makes `w/<id>/`, copies the harness template into it, delivers rules and registers it. Any failure removes the new folder and leaves no entry. A killed one can leave the folder, which blocks nothing and which `ccm space doctor` reports. It prints the path. `--repo` also opens that repo in it and links it, when its type is `by_repo`. The kb is opened in `worktrees/kb`, never linked, and does not choose the type.
- **`link` and `unlink`** set and clear `linked_repo` on an active workspace, and touch no checkout. `link` replaces the current one. It asks GitHub only for a repo not registered yet. It refuses the kb, an archived repo and a type that is not `by_repo`. **`get`** prints workspace details, the linked repo among them; `--path` prints only its canonical path.
- **`rename`** keeps the old name as an alias unless another workspace in the space already holds it (as a `name` or `alias`, case-insensitively).
- **`archive`** first refuses, also with `--force`, while a session known to the session daemon works in the workspace, other than the one that runs the command, or while a running daemon cannot say. The app does the same for the sessions it lists. It then runs in this order, and a refusal at 1 or 2 changes nothing:
  1. Refuse if any copy in `worktrees/` or `read/` has uncommitted changes, or commits that no branch or remote ref contains. Edits hidden from `git status` with `skip-worktree` or `assume-unchanged` count as changes. Finder's `.DS_Store` directly in `worktrees/` or `read/` is ignored. Also refuse ignored `.env` and `.env.*` files at any depth outside ignored directories. List their paths and tell the user to move them to the workspace’s `scratch/` or delete them. An ignored template such as `.env.example` is disposable only when it is byte-for-byte identical to a tracked file. Other ignored files are disposable.
  2. Refuse while the workspace has open todos, unless `--force`.
  3. In one write, record each worktree's repo, dir and current branch and set `archived_at`. An entry in `repos` with no worktree, or whose worktree is on no branch, moves to `landed_repos`.
  4. Remove the worktrees and `read/`, and delete unused branches.

  Every command that removes a checkout moves it and git's record of it to a folder of its own in `repos/<id>.removing/`, then deletes both. The next command that opens or removes a checkout of that repo finishes an interrupted deletion. Files that changed meanwhile are kept, and neither they nor files that cannot be deleted stop another command. `ccm space doctor` reports what is left. A copy that cannot be removed is reported. Running `archive` again on an archived workspace retries step 4.
- **`unarchive`** clears `archived_at`, runs `git fetch --prune` on each repo in `repos` so remote-deleted branches are not misread from stale `origin/*` refs (when a fetch fails, it says `origin` could not be checked and uses the refs already there), and reopens each recorded branch from the main copy or from `origin`. A branch that is gone is skipped with the `ccm repo add` command that starts a new one. A branch open elsewhere, or whose folder something else occupies, is skipped with the `ccm repo add --branch` command to run in the workspace once the way is clear. The other repos and the exit code are unaffected. `repos` then keeps only the worktrees that are open: a repo whose branch is gone, or was never recorded, moves to `landed_repos`, and one whose branch could not be reopened is dropped until that command lists it again. Any other git failure is reported after every branch was tried, and running `unarchive` again retries it. Until a run ends without one, `repos` and `<id>.restore.json` keep every entry.
- **Unused branch:** a branch still named after the workspace ID whose tip another ref contains. Every commit in its reflog must also be reachable from a ref. A reset can leave the only record of a local commit in the branch reflog, so keep that branch for restore.

### Repos

The catalog is everything on GitHub under the space's `clone` owner, plus every repo in the registry. `ccm` lists it through `gh`, with the token of the space's `github_account`, whatever `$PWD` is.

- **`ls`** marks repos open in this workspace. Offline, it lists registered repos and says so. `--path` prints only the main copy's path for one exact name, and fails for a repo with no main copy. It never fetches.
- **Renames:** a GitHub listing is matched by `github_id`. A new name updates `name` and `url`, and the old name becomes an alias. The folder never moves.
- **`add`** clones the repo if needed (blobless, into a temporary folder that is renamed into place, and an unfinished one is deleted on the next try), fetches, and opens `worktrees/<dir>` on a new branch from the default branch. `<dir>` defaults to the repo's name, or `kb` for the kb. The branch is `<workspace id>`, or `<workspace id>-<dir>` with `--as`. An existing `<dir>` is refused with its path, advice to edit there if the repo matches, and the `--as` hint, and an archived repo with the `ccm repo unarchive` command. `--branch` opens an existing branch instead, from the main copy or from `origin`, as `unarchive` does. It refuses one that is open elsewhere, and offline uses the refs already there. An entry in `repos` whose folder is gone gives way to the new one, and its repo moves to `landed_repos`.
- **`read`** fetches, then prints `read/<name>@<sha>` for the latest default-branch commit. Snapshots belong to repo IDs. When another repo owns that path, append `-<repo id>` and reuse that distinct path on later reads. The copy is built under a temporary name and moved into place, so a folder that exists is complete. `ccm` never changes it afterwards. The repo does not join the workspace's `repos`.
- **`land`** squash-merges one worktree's branch into the default branch, under the repo's lock. It works only for repos owned by the space's `github_account` with an `origin` remote; repos without `origin` are refused with "push to GitHub first", others such as a team's are refused with "open a PR", and the kb is sent to `ccm kb land`. Agents run it only when the user says to merge.
  1. Refuse if the worktree or the main copy has uncommitted changes, or the main copy has commits `origin` lacks.
  2. Fetch, then squash-merge and commit in a temporary detached worktree at `origin`'s default branch, with git hooks off. On a conflict, name the files.
  3. Push that commit. A refused push is reported. The temporary worktree is removed whatever happens, so a failure leaves the main copy untouched.
  4. Fast-forward the main copy, which fires its `post-merge` hook only for work `origin` has accepted. Allow ten minutes including the install. If the hook times out after `HEAD` moves, warn with the command to rerun it.
  5. Remove the worktree and its branch. If work was added after the push, keep both and warn with the `git rebase --onto` command that leaves only that work to land. The repo joins `landed_repos`, and its entry leaves `repos` unless the worktree was kept. Landing into `spaces.<space>.harness` then runs `ccm space sync`. With `--json`, return the new commit SHA.
- **`rm`** removes a worktree under `archive`'s step 1 checks, deletes an unused branch and takes its entry out of `repos`. The repo does not join `landed_repos`. `ccm space doctor` reports an entry of `repos` whose folder is gone from an active workspace, or that has no branch on an archived one. `ccm space sync` moves its repo to `landed_repos`. Neither touches a workspace whose folder is missing, whose `worktrees/` is a symlink or that has an unfinished `land`, `rm` or `unarchive`. The app reads a missing worktree as landed as soon as its folder goes.
- **`archive` and `unarchive`** toggle `archived_at` on the repo in `registry.json` only: metadata-only, never refusing on open todos and never deleting the main copy.
- An unknown repo name fails with the closest matches.
- **Limits:** clones, fetches, new checkouts and the harness's `setup` may take 30 minutes, and a connection that stalls for one or two ends sooner. Other git commands get two minutes. A clone or fetch for a new workspace does not hold the harness, so other workspaces go on. Making its checkout does.
- **Checkouts** are made in `repos/<id>.opening/` and moved into place once complete. The next command that opens the repo discards one that was cut short.
- **Guidance:** when `add`, `read`, `rm` or `unarchive` did its work but could not refresh the workspace's generated guidance, it succeeds with a warning. Files added to a generated folder stay while its own are kept current, an edited one is preserved and stops that folder's updates, and `__pycache__`, `*.pyc` and `.DS_Store` are ignored.

`land` exists because git accepts a second `merge --squash` while a first is staged, and commits both as one. In a space, `scripts/land.sh` calls it, closes todos with `ccm todo`, then installs what changed since `refs/land/ship-base`, which marks the last commit whose installs ran.

## Todos

`ccm todo` keeps its commands. `--project` becomes `--repo <repo>` and `--workspace <ref>`, and an item's `project` field becomes `repo` or `workspace`. A new item with no target goes to the one repo open in the workspace, the kb aside, else to its linked repo, else to the one repo it landed. With several open, the command asks for a target. In a workspace, `ls` and `ready` list its own todos and those of its open or linked repos and the ones it landed.

## App

- **New** and **Archive** call the same `crates/core` functions as the commands. Nothing is created before the first send, and an untitled workspace shows its type in italics, such as *New case*, until the first AI title lands. A failure keeps the draft with **Try again** and **Copy error**.
- A pressed **Send** completes without its window: once the start screen is left or its window closes, the prompt, images and tab go to the session exactly once and no window moves. A failure nobody sees raises a notice, and the start screen comes back with its banner, text and images. Quitting before the session starts stops the send. The next launch has the draft without its images. A failure over an empty box offers no **Try again**, and leaving it so ends it. While the box lacks some of what was sent, **Restore prompt** puts it back, images included, ahead of what was typed since.
- Each window has its own start screen for a space or repo, with its own draft, type, model and send. **New** opens what waits there and no window shows: this window's send under way, then a failed one, then a draft. Pressed again it steps to the next. Stashed prompts are shared.
- **+ New** under a repo creates a workspace linked to that repo and opens it there; if `workspace create` succeeds and `repo add` fails, `ccm` deletes the freshly minted empty workspace and its registry entry so retrying **Try again** leaves no orphan folders. **+ New** when filtered on a space lazily creates an empty workspace of the space's default type; when unfiltered, it opens the `All` popover with quick-create per space and recent workspaces.
- An archive refusal lists what blocks it. **Archive anyway** is offered only for open todos.
- **Selector:** a workspace appears once. `spaces.<space>.kb` never appears as a repo group in the selector or **+ New**. Sections follow the workspace's type. A repo's row, its session count, its filter and the `<repo> · <workspace>` labels all cover the same workspaces: those of its `by_repo` type linked to it. A repo's row opens over its workspaces when the filter is that repo or a workspace under it. One opened or closed by hand stays so in that window until it is picked again.
- **Repos without workspaces:** when three or more repos of a space have no workspace shown under the current Archived setting, the last row of its `by_repo` section folds them as muted "37 more repos" ("40 repos" when it is the only row). ↵, a click, → and ← toggle it, and it lists them A–Z under it, archived ones dimmed and last. It is closed each time the popover opens, except around the picked repo. A search has no fold.
- **Sessions of an archived workspace** open and read as any other. The box keeps its draft and starts no turn there: a line over it offers **Unarchive**. A turn already running can still be steered and stopped. A workspace whose repo alone is archived keeps its checkouts, so its sessions go on.
- **Archived repos:** archiving a repo tucks the workspaces linked to it away while `Archived` is OFF without altering their own `archived_at`, so unarchiving brings active ones back; other workspaces still show, and searching with `Archived` OFF folds tucked children under archived matches.
- **Selector behaviors:** labels, archived visibility, inline rename, alias editing, `⌘P` / `⌘⇧A`, right-side checkmark, hover-only `⋯`, and browse-only space pills. The highlight stays on its row when rows move, and goes to the first row once its own is gone. A refused name or alias stays in its field with the reason, or is said in a notice once the field is gone. The changed sections get a pinned target under `screenshots/workspaces/` before they are built.
- **Selector search:** a plain word matches names, aliases and the name of the repo a workspace is listed under; one with a `/` also matches folder paths, in **+ New** too. Matches on a workspace's or repo's own name or alias come first. Each workspace is listed after its repo, or its space when every space is searched.

## Invariants

| Condition | Result |
|---|---|
| A workspace or main copy is renamed | Only `registry.json` changes; no folder moves |
| An agent holds a `read/` path | `ccm` never changes its files while the workspace is active |
| Two commands touch one repo | They run one after the other |
| Any refusal | Checkouts, branches and commits stay as they were |
| Work exists only locally | No command deletes it; `--force` skips only the todo and `archive_needs` checks |

## Verification

- **Core, against real git in a `TempDir`:** create rollback; alias uniqueness on `rename`; archive order, each refusal and the retry; which entries `land`, `archive`, `unarchive` and `sync` keep in `repos` or move to `landed_repos`; unarchive with a missing, remote-only, remote-deleted and renamed branch, and offline; unused-branch detection; rename by `github_id`; repo archive/unarchive; `add` twice, of an archived repo, `--as` and offline; an interrupted `read`; two processes in `read`, `add` and `land` on one repo; `land` conflict and refused push leaving the main copy and its hooks untouched, missing `origin`, harness sync trigger, JSON SHA output and a repo with another owner.
- **GitHub:** a stub `gh` for listings, renames and account selection.
- **App:** `New` (including rollback when `repo add` fails) and `Archive` end to end on the core functions, `kb` exclusion from selector groups, linking and unlinking from `⋯`, repo archive/unarchive visibility, and picture cases for the sections and a repo filter.
- **Gates:** `make test`, `make perf` and `make test-live`.
