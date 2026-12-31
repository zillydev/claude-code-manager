# Harness, kb and guards

Part 2 of 2. [Workspaces and repos](2026-12-23-workspaces-and-repos.md) covers the registry, layout and repo commands this builds on.

## Problem

Each space needs its own rules, skills and settings. `proj` and `feat` each carry them inside about 3,000 lines of near-duplicate Python, which drift apart: a fix to one rarely reaches the other. `claude-code-manager` is public, so nothing particular to a space can live in it. A **harness** is an ordinary repo holding what makes one space different; `ccm` reads it and does the work.

## Non-goals

- Inheritance between harnesses, and custom guard rules.
- How work ships: that is guidance in each `rules.md`.
- Migrating existing folders and rewriting existing kb notes beyond their command names.

## Who owns what

| Place | Holds |
|---|---|
| `ccm` | The engine, shared guards, what a new workspace holds, and instructions for its own commands and for automations |
| Harness (one repo per space, such as `workbench`) | One space's rules, skills, settings and tools |
| `dotfiles` | What applies to the whole Mac: `global.md`, global skills, `bin/gh` (`~/.local/shims/gh`), agent CLI settings and the code that merges them |

No space, account or organisation is named in `ccm`'s source.

## Harness layout

```text
space.toml         settings
rules.md           read by every agent in the space
skills/            available to every agent in the space
setup, doctor      optional executables, run after ccm's own steps
```

```toml
clone           = "git@github.com:acme-inc/{name}.git"
github_account  = "alice-work"
kb              = "git@github.com:alice-work/kb.git"
protected_files = ["~/.acme-credentials"]
```

- `clone` and `github_account` are required; unknown keys are errors. Anything else in the repo is ignored.
- `ccm` reads the harness's main copy only, so an unmerged edit affects no session.

## Spaces

```text
ccm space add <space> --root <dir> --harness <git url>
ccm space ls
ccm space rm <space> [--force]
ccm space sync [<space>]
ccm space doctor [<space>]
```

- **`add`** requires non-overlapping canonical space roots. It clones the harness and kb into `repos/`, registers the space, syncs, then runs `setup`. On a new Mac this is the whole install. A failure before registration leaves no entry.
- **`rm`** forgets a space and updates the roots in the Codex guard script. Files in the space stay in place. It refuses while the space has active workspaces. Archived ones need `--force`, because their names, aliases, former folders and the branches recorded to restore them are forgotten too.
- **`sync`** rewrites what agents load. It runs after `workspace create`, `repo add`, `repo rm` and `unarchive` for that workspace, and at the end of a `ccm repo land` into the harness for every active workspace in the space.
- **`doctor`** checks `space.toml`, the registry against disk, delivered rules, hooks and the kb, then runs the harness's `doctor`. The harness's pre-commit hook checks its `space.toml` and refuses newly added workspace types; `doctor` warns of ones still there ([Workspaces without types](2026-12-31-remove-workspace-kinds.md)).

## Rules delivery

An agent reads, from general to specific: `global.md`, `ccm`'s own instructions, the space's `rules.md`, `ccm`'s automation rules in an automation, the workspace's `AGENTS.md`, then each open repo's `AGENTS.md`.

| Client | Space rules | Open repos' `AGENTS.md` (or `CLAUDE.md` fallback) |
|---|---|---|
| Claude Code | Generated `<root>/AGENTS.md`, found by walking up | Loaded natively on reading files there |
| Codex | Printed by `ccm hook` at session start | Printed with them |
| Antigravity | Copy in `w/<id>/.agents/plugins/<space>/` | Generated copy in `w/<id>/.agents/rules/<dir>.md` with `trigger: always_on` |

Codex hook entries stay constant across space changes and sync. Sync saves the root check in both the guard and a separate fallback script. Add and sync explain pending approval. Start `codex`, choose "Review hooks" or enter `/hooks`, then press `t`. Doctor checks both hooks through `hooks/list`, fails for missing, modified, disabled or untrusted hooks, skips absent Codex and warns when status is unavailable. Codex sets `"additionalContextLimit": 20000` on `ccm hook`'s `SessionStart` entry in `~/.codex/hooks.json` so `ccm` instructions, `rules.md` and open repos' `AGENTS.md` are never silently truncated at Codex's 2,500-token default. For Codex and Antigravity, an open repo in `worktrees/<dir>/` with `CLAUDE.md` and no `AGENTS.md` falls back to `CLAUDE.md`. Antigravity loads only activated repo rules. Each copy merges `trigger: always_on` into the source frontmatter and names the source in one line that gives it precedence if the two differ. Sync replaces managed links with copies. Repo operations and session hooks refresh those copies, and `ccm space doctor` reports stale ones with `ccm space sync` as the fix. Neither `<root>/AGENTS.md` nor `w/<id>/AGENTS.md` gets a sibling `CLAUDE.md`, so Claude Code never skips parent guidance. Everything generated is replaced whole and never edited by hand. A running session keeps the rules it started with.

`ccm`'s instructions ship in the binary and change with the commands they describe:

```markdown
## Workspace and repos

- **Prior work:** before starting, look for a workspace that already covers it with `ccm workspace ls <text>`, and again with `--archived`.
- **Repo link:** when the work is a change to one repo, `ccm workspace link <repo>` lists this workspace under it (never `kb`); `ccm workspace unlink` lists it on its own. Opening or removing worktrees changes neither.
- **Workspace `AGENTS.md`:** before your first report, create `AGENTS.md` in the workspace root, and rewrite it before each later report: `## Context` (the ask and what counts as done), `## Status` (the answer, or where each branch stands and the next step) and `## Links`. It loads on every session, so keep it short and current-state only, with history, evidence, drafts and logs in `notes/` behind a link. Name the workspace in the words someone would search: `ccm workspace rename . "<name>"`.
- **Find a repo:** `ccm repo ls [text]`.
- **Read one:** `ccm repo read <repo>` prints a read-only copy under `read/`. Run it again for newer code; don't edit there.
- **Change, build or test one:** `ccm repo add <repo>` opens it in `worktrees/<repo>` on its own branch (`--as <dir>` for a second checkout; `ccm repo rm <dir>` drops it). Read its `AGENTS.md` (or `CLAUDE.md`) first.
- **Before the first push,** rename the branch: `git branch -m <name>`.
- **Main copy:** `ccm repo ls <repo> --path` is merge-only (never edit or commit directly there); use it only to install or run a repo's land or setup script.
- **Repos outside the catalog:** clone them into `scratch/`.
- **Guards:** obey guard refusals; follow the path a refusal names instead of routing around it, and tell the user if a refusal is wrong. `ccm space doctor` checks a space's guidance and hooks, and `ccm space sync` refreshes them.
- **Todos:** `ccm todo add "<title>" --workspace` (or `--repo <repo>`, `--space <space>`, or `--parent <ref>` to inherit scope). Optional `--body "<details>"`, `--tag <tag>`, `--attach <path>`. List with `ccm todo ls --workspace` or `ccm todo ready --workspace`. Use `ccm todo reparent <ref> <parent-ref>` to move a subtree or `ccm todo reparent <ref> --root` to detach it. Finish or move workspace items and finish or release claims before archiving.

## Knowledge base

- **Search before exploring:** `ccm kb search <query>`, then `ccm kb show <note>`.
- **Update without asking:** `ccm repo add kb`, edit the notes, then `ccm kb land -m "<message>"` (checks, commits, rebases, pushes, and removes `worktrees/kb`).
```

## Knowledge base

The kb is a repo the space points to, so `repo read kb` and `repo add kb` work as for any other.

```text
ccm kb search <query> [--domain <d>] [--env <e>] [--limit <n>]
ccm kb show <note>
ccm kb land [<dir>] -m <message>
ccm kb audit [--days <n>]
```

- **`search` and `show`** cover every committed Markdown note in a declared domain folder. Missing or invalid frontmatter leaves the title and body searchable. Each read pins one Git commit, fetches first if the last fetch was over 10 minutes ago and can continue offline.
- **`land`** checks added and changed notes and any links the landing breaks in other notes. It checks again after rebasing onto the default branch. Existing problems in untouched notes do not block landing. Under the repo lock it pushes, removes the copy and unlinks the kb. `<dir>` defaults to `kb`. A failed check, conflict or refused push keeps the copy and explains the fix. Landing needs no user approval.
- **Schema:** `kb.toml` declares domains. Its optional `env` list restricts note environments to the listed values. Without the list, a note’s `env` is free text. Notes require `summary` (at most 110 characters) and `verified`, with optional `keywords` and `env`. Links between notes and to headings must resolve. Checks and search ignore files outside domain folders, including `index.md`. There is no generated index.
- **`audit`** lists note problems, notes unverified for 90 days, notes over 150 lines and copies left unlanded. `space doctor` lists note problems as warnings and can pass with those warnings.

## Guards

`ccm hook` runs before each agent command or edit, in every client. It refuses:

| Action | Message points to |
|---|---|
| Editing a main copy, outside a merge | The open worktree path in this workspace or `ccm repo add <current name>` |
| Editing inside `read/` | The open worktree or `ccm repo add <current name>` using the snapshot’s Git owner and registry ID, or `ccm space doctor` for unknown checkouts |
| Editing `registry.json` or `todos.json`. Also `rm`, `rmdir`, `mv` or `find` on a folder that holds either file or a main copy, including by a glob in the last path component | The `ccm` command that changes them, or removing just the files meant |
| Starting `claude`, `codex` or `agy` outside an active workspace's own folder | The workspace's folder, or `unarchive` |
| A command or path naming one of `protected_files` | Asking the user |

- **Fail closed.** A malformed registry refuses the action. Each pre-tool hook calls a generated script in one line. Missing scripts give a native refusal with terminal recovery instructions. For a missing Codex guard, `ccm-roots.sh` allows calls outside all spaces. If both scripts are missing, Codex refuses everywhere. The script does the same for missing, crashed or timed-out `ccm`. The global Codex hook does this only in registered space roots and their descendants, using the roots saved at sync and the hook's working directory. Elsewhere it allows the call.
- Codex checks agent launches only for sessions inside a registered space root, regardless of the tool's working directory or launch target. Other checks apply everywhere.
- A git pre-commit hook in each main copy refuses commits other than merges, which covers edits made from a shell.
- `protected_files` matches names from every space's committed `space.toml` everywhere. An unreadable config disables only that space's list. Logs omit the command.
- `ccm hook log [--days <n>]` counts refusals per guard and lists them.

## Harness contents

- **Each harness:** the space's rules file becomes `rules.md`, with its research or on-call method in it. Conventions such as branch names are lines in `rules.md`. Tool and token checks move to `doctor`. A tool that must not open a window for an agent refuses by itself.
- **A harness for the user's own repos** also covers `ccm repo land` on the user's "merge", and publishing a new project when the user asks: create a private GitHub repo, push every branch, `ccm repo add` it, and delete the original folder once nothing in it is unpushed.
- **`dotfiles`:** holds the `gh` wrapper alongside `global.md`, global skills and agent settings. `install.sh` applies them and runs from a `post-merge` git hook that does nothing outside the main copy, since worktrees share a repo's hooks.

## Order of work

1. Registry, workspaces and repos in `crates/core` and `ccm`, then the app.
2. Spaces, harness reading and rules delivery.
3. Kb, then guards.
4. Each harness and `dotfiles` on their own branches.
5. Migration (its own spec), then delete `proj` and `feat`.

Until step 5, `proj` and `feat` serve the real spaces and `ccm` runs only against throwaway ones. Their unmerged `uuid-projects` branches and tests are the reference for behaviour, and are not landed.

## Verification

- **Core, in a `TempDir`:** space add, sync and doctor with a sample harness; every `space.toml` error; two spaces with different accounts; kb search and show during a land; two lands of the same note; each kb check.
- **Guards:** every row above (including editing inside `read/`) in each client's input format, with wrapped and nested shell commands, a malformed registry, a crashing hook and a missing `ccm`.
- **Live (`make test-live`):** verify pending and trusted Codex homes without bypassing hook trust. Each real CLI loads all rule layers and skills in a workspace, and refuses an edit to a main copy or `read/` both normally and with `ccm` missing.
- **Public source:** a `checks.toml` rule refuses the two spaces' names and accounts in production code.
- **Gates:** `make test`, and `make test` in each harness and `dotfiles` where it exists.
