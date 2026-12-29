# ccm

`ccm` manages spaces, workspaces, repos, knowledge-base notes, todos, and pre-tool agent hooks, reads [Claude Code](https://claude.com/claude-code), [Antigravity CLI](https://antigravity.google) (`agy`), Codex CLI and OpenCode sessions without loading their files, queries across all of them, and spawns and steers live ones. It runs on macOS and Linux and needs neither the Claude Code Manager app nor its UI toolkit.

## Install

With [Rust](https://rustup.rs) installed:

```bash
cargo install --git https://github.com/zillydev/claude-code-manager --locked claude-code-manager-cli
```

That puts one binary, `ccm`, in `~/.cargo/bin`; the trailing package name picks it out of the repo's other binaries (the app's), which cargo otherwise refuses to choose between. From a checkout, `cargo install --path crates/cli --locked` builds the same one. `ccm --version` prints the version installed.

Agents drive `ccm` through two skills that ship in the same repo:

```bash
npx skills add zillydev/claude-code-manager                        # session-read and session-run
npx skills add zillydev/claude-code-manager --skill session-read   # or just one
```

## Spaces and workspaces

Register a space with `ccm space add <space> --root <dir> --harness <git-url>`. The harness supplies a committed `space.toml` with `clone` and `github_account`, an optional `kb` URL and an optional `protected_files` list. Define types in `[kinds.<key>]` tables in display order. Each key starts with a lowercase ASCII letter and contains only lowercase ASCII letters, digits and hyphens. Give each type a `title` and a `kinds/<key>/template/` directory. Mark exactly one with `default = true` and at most one with `by_repo = true` for work started under a repo. The optional `kinds/<key>/rules.md` follows the space rules. After registration, `ccm` syncs guidance and runs the harness’s executable `setup` from its main copy with `CCM_SPACE` and `CCM_SPACE_ROOT` set. A sync or setup failure leaves the registration in place. `ccm space ls` lists registered spaces. `ccm space rm <space>` forgets the space after all workspaces are archived and leaves its files in place. Pass `--force` when it has archived workspaces, which cannot be restored afterwards.

`ccm workspace create --space <space> --name <name> [--kind <key>] [--repo <repo>]` prints the new folder. Omit `--kind` for the space's default type, or with `--repo` (other than `kb`) for the type grouped by repo. `--repo` opens that repo in the workspace, and links it only when the type is grouped by repo and the repo is not the knowledge base. `--repo kb` opens `worktrees/kb`, takes the default type and leaves the workspace on its own. Inside a space you may omit `--space`. Names are optional. Pass `--alias` once per alias. `ccm workspace ls [text] [--repo <repo>] [--kind <key>] [--space <space>]` searches names, aliases and repo names, most recently active first. It shows running sessions when present, otherwise total sessions. It never starts a daemon. A question mark means that source was unavailable. Use `ccm workspace get [ref]` for the path and running IDs, or `--json` on either command for the full lists. Add `--archived` to search archived workspaces instead.

Use `ccm workspace set-kind <key> [ref]` to switch an active workspace in place. It adds missing template files and missing `##` sections in `AGENTS.md`, keeps your edits and prints the new rules path if present. A type not grouped by repo drops the linked repo. Repeat the command to restore missing template files. After sync removes a type, existing workspaces keep its key without its guidance or archive requirement.

Use `ccm workspace get [ref] --path` to locate a workspace by ID, path, name or alias. Without a reference it finds the workspace containing the current directory. `ccm workspace rename <ref> <name>` keeps the old name as an alias when available. Use `ccm workspace alias add|rm <ref> <alias>...` to manage aliases.

`ccm workspace link <repo> [ref]` lists an active workspace under a repo (requires a repo-grouped type and rejects the knowledge base), and `ccm workspace unlink [ref]` lists it on its own. Neither touches its worktrees, and opening or removing worktrees never changes the link. `ccm workspace get` shows it.

Target todos with `--repo <repo>`, `--workspace <ref>`, `-w` for the current workspace, or `--space <space>`. With exactly one repo open, new todos default to that repo, and with none open to the linked one. `ccm workspace archive [ref]` lists any open workspace todos that block the archive. Move or finish them, or pass `--force` to keep them open. `ccm workspace unarchive <ref>` reactivates the same folder.

Once a space exists, use an active workspace's own folder for `ccm session spawn --cwd`. Outside spaces, pass `--allow-unregistered` and also `--allow-worktree` for a linked worktree.

### Agent guidance

Run `ccm space sync [space]` to refresh one space or all registered spaces. Sync installs the global hooks for Claude Code, Codex and Antigravity before updating active workspaces. Sync preserves unrelated settings and reports conflicts with edited files. Landing the harness refreshes the whole space. Creating or restoring a workspace populates its skills.

Each client reads the workspace’s `AGENTS.md`. Keep workspace notes there so Claude can also discover the parent space’s `AGENTS.md`. That file combines CCM’s built-in instructions with the harness’s `rules.md`. Codex discovers it through the space’s empty `.ccm-space` marker when `project_root_markers = [".git", ".ccm-space"]` is set in `~/.codex/config.toml`. Codex receives space rules at startup when discovery is blocked. Antigravity receives them at startup in every workspace. OpenCode reads each `AGENTS.md` itself, an open repo’s once it reads a file there, and takes the space and type rules from the generated `.opencode/opencode.json`. Keep your own OpenCode settings for a workspace in an `opencode.json` at its root, where `opencode mcp add` also writes once that file exists.

Startup hooks supply the current workspace type’s optional `rules.md` (up to 6,000 characters) and list the instruction files for open checkouts. Read the file named by `ccm repo add` before changing a checkout. The notice goes to stderr, including with `--json`. Each checkout supplies the first safe file among `AGENTS.md`, `CLAUDE.md` and `.claude/CLAUDE.md`. Read-only snapshots supply no rules.

When the harness has a `skills/` directory, Claude finds it through the space’s `.claude/skills` link. The only generated workspace directory is `.agents/skills/`, a plain copy shared by Codex and Antigravity. Without harness skills, sync generates no workspace files or directories. Workspace templates and personal notes stay in place.

Sync removes managed workspace hooks and their empty directories. Archived workspaces get the same cleanup on `ccm workspace unarchive`. If you edited a workspace hook in `.claude/settings.json` or `.agents/plugins/<space>/hooks.json`, CCM keeps the registration and its guard script together. Save your edits elsewhere, restore or remove the conflicting registration, then run `ccm space sync` again.

To approve Codex’s hooks, start Codex, choose “Review hooks” or enter `/hooks`, then press `t` to trust the reviewed hooks. Check setup with `ccm space doctor`. Adding or removing spaces preserves approval. Run sync separately in each alternate client home.

### Guards and recovery

Sync installs pre-tool hooks for Claude Code, Codex, Antigravity and OpenCode. Edit the worktree named in a refusal or use `ccm repo add` with the current repo name. Manage registry and todo files with the CLI. Sessions launched inside a registered space must start other agents at an active workspace root. File protections apply everywhere. If a protected file is needed, ask the user. Protected names come from the harness’s committed `space.toml`, and the harness pre-commit hook validates the staged version.

`ccm hook log [--days <n>]` lists refusals and counts them by guard over the last seven days by default. It stores the time, client, rule and reason. A `guard-error` entry names the input to repair when the hook cannot reach a decision. It omits tool input, including command text.

If a global guard cannot reach a decision, the client checks the session folder against the last installed space roots. It blocks calls inside a space or when the folder cannot be verified, and allows calls outside spaces. From a terminal, make sure `ccm` is on the client’s PATH. Run `ccm space doctor [space]` to check the committed config, registered folders, delivered guidance, hooks, KB and, while OpenCode’s service runs, the guard in each workspace it has open, followed by the harness’s optional `doctor`. Doctor reports problems without repairing them. Follow its instructions and run `ccm space sync [space]` before starting another session.

OpenCode runs the guard as a plugin, `.opencode/plugins/ccm-guard.js` in each workspace, and asks for no approval. An agent can move its session only inside a workspace. These leave its tools unguarded without a word:

- a plugin that OpenCode cannot load
- `"plugins": ["-ccm.guard"]` in your own OpenCode config
- with OpenCode’s `full_codemode` flag on, files a script reads or writes through `Bun`
- with its `machines` flag on, a path on another machine or relative to a folder the agent moved to

OpenCode’s background service keeps the PATH it started with, so after putting `ccm` on your PATH run `opencode service restart`. With only OpenCode’s desktop app installed, that is `/Applications/OpenCode.app/Contents/Resources/opencode-cli service restart`, or on Linux `/usr/share/opencode/opencode-cli service restart`.

## Repos

In a space, `ccm repo ls [text]` lists the configured GitHub owner's repos and local registrations. A star marks open worktrees. Offline results cover registered repos. `ccm repo ls <name> --path` prints the main copy's path if one exists. `ccm repo archive <repo>` and `ccm repo unarchive <repo>` change the repo's archive status without moving files.

Run the following commands from a workspace or one of its subdirectories.

- `ccm repo read <repo>` prints a detached snapshot under `read/`. Run the command again for the latest default branch. Keep the snapshot unchanged.
- `ccm repo add <repo> [--as <dir>] [--branch <branch>]` opens a new branch under `worktrees/`. Use `--as` for another checkout of the same repo and `--branch` to open a branch that already exists.
- `ccm repo rm <dir>` removes the checkout. A branch with unique commits stays in the main copy.
- `ccm repo land <dir> -m <message>` squash-merges a personal branch in a temporary checkout. After the push succeeds, it fast-forwards the main copy and removes the worktree and branch. Use a PR for a team repo. With `--json`, the result includes the landed `sha`.

Workspace archive checks every checkout, including detached snapshots and submodules. Save uncommitted work and give detached commits a branch before archiving. `--force` skips only open workspace todos. If Git refuses cleanup, fix the reported checkout and run archive again. Unarchive fetches with pruning and reopens recorded branches. It reports missing branches and uses local refs when offline.

## Knowledge base

Inside a space with a configured kb, run `ccm kb search <query> [--domain <name>] [--env <value>] [--limit <n>]` and `ccm kb show <domain/slug>`. A unique slug works too. To keep a phrase together, pass the double quotes through the shell, for example `ccm kb search '"build cache"'`. Search ranks notes matching all terms first and reports partial matches only if there are no full matches. Environment filters include notes that apply everywhere.

Search and show cover every committed Markdown note in the domain folders declared in `kb.toml`. You can find a note by its title and body even with malformed or missing frontmatter. Checks and search ignore files outside those folders, including `index.md`.

Reads pin one Git commit. After ten minutes, `ccm` fetches before reading and uses local refs if the fetch fails. `ccm kb audit [--days <n>]` reports notes older than 90 days by default, notes longer than 150 lines and unlanded work. It also lists note problems and exits with status 1 when it finds them. `ccm space doctor` treats those problems as warnings.

Use `ccm repo add kb` to open `worktrees/kb` regardless of the repository’s name. Edit notes, then run `ccm kb land -m "Describe the change"` from the workspace. For a custom checkout, use `ccm kb land <dir> -m <message>`. The command checks added and changed notes and any links the change breaks in other notes. Earlier issues in untouched notes do not block landing. It commits edits, rebases in a temporary checkout, repeats the checks, pushes and unlinks the copy. On failure, inspect the reported files in the retained worktree. A retry after an interrupted push checks what the remote received.

Define the domains in `kb.toml`. Omit the top-level `env` list to accept free text, or supply it to restrict note environments to the listed values.

```toml
env = ["local", "hosted"]

[[domain]]
name = "tools"
title = "Tools"
description = "Local utilities and commands"
```

Save notes directly under a domain as `<domain>/<unique-kebab-case-slug>.md`. The summary is limited to 110 characters. Use an ISO date for `verified`. Omit `env` and `keywords` when unnecessary. Include a level-one title and use relative links to other notes and headings.

```markdown
---
summary: How to inspect a build cache
verified: 2026-12-23
keywords: [storage, diagnostics]
env: local
---
# Inspecting a build cache
```

## Where it reads

| CLI | Default root | Override |
| --- | --- | --- |
| Claude Code | `~/.claude` (`$CLAUDE_CONFIG_DIR`) | `--root` |
| Antigravity CLI | `~/.gemini/antigravity-cli` (`$CCM_AGY_ROOT`, `$CCM_AGY_HOME`) | `--agy-root` |
| Codex CLI | `~/.codex` (`$CODEX_HOME`) | `--codex-root` |
| OpenCode | `~/.local/share/opencode/opencode.db` (`$OPENCODE_DB`, `$XDG_DATA_HOME/opencode/opencode.db`, `$CCM_OPENCODE_HOME`) | `--opencode-root` |

A root flag (`--root`, `--agy-root`, `--codex-root`, `--opencode-root`, before the subcommand) leaves out every other CLI unless that CLI's environment variable is set. With no flag, all four are read from their defaults. The `session` reading commands and `sessions` never write to a session file.

## Read one session: `ccm session`

A session is named by its id, a unique prefix of 4+ characters, or its file's path. A turn is its number or a message-id prefix, and a tool call is `<turn>.<k>`. Every command stops at a token budget (default 6K, `--budget`) and prints the command that continues; `-o <file>` writes everything.

```bash
ccm session info <session-id>              # how big it is, and which command to read it with
ccm session outline <session-id>           # one entry per prompt and per reply
ccm session read <session-id> --from 12 --to 18 --detail calls
ccm session find <session-id> 'E0308'      # search prose, tool inputs and tool results
ccm session show <session-id> 8fa93966.4   # one tool call's whole input and result
ccm session files <session-id>             # files read, edited or written
ccm session commands <session-id> --failed # shell commands that failed
ccm session chunks <session-id> --target 20000
```

## Ask across sessions: `ccm sessions`

`ccm sessions` keeps turns, tool calls and harness events in a local SQLite cache (`~/Library/Caches/claude-code-manager` on macOS, `~/.cache/claude-code-manager` on Linux; `--cache-dir` or `$CLAUDE_CODE_MANAGER_CACHE_DIR` moves it), reads only changed sessions, and counts copied fork or resume turns once.

```bash
ccm sessions list --repo my-repo --since 30d
ccm sessions find 'force-push' --since 90d
ccm sessions prompts --after-interrupt
ccm sessions report failures --provider agy
ccm sessions retro --repo my-repo --since 14d --budget 1500
ccm sessions sql "select provider, program, count(*) n from commands group by 1, 2 order by n desc limit 10"
```

Combine `--repo <repo>`, `--workspace <ref>`, `--kind <kind>` and `--space <space>` across session queries. Active and archived workspaces match their current names, aliases, and linked and open repos. Reading a snapshot alone opens no repo. A repo name covers all spaces unless narrowed. Outside workspaces, only `--repo` applies, matching whole folder components against the name and aliases, ignoring case. Sessions in migrated folders follow the longest matching current or former workspace path. An unreadable registry produces a warning and folder labels. Registry filters fail in that case.

SQL views include `workspace` (name or outside folder), `repos` (comma-separated), `kind` (workspace type) and `space`. `sessions.cwd` retains the recorded folder. Use `turn_kind` on turns and prompts, `child_kind` on children and `post_kind` on board posts. Try `ccm sessions sql "select workspace, repos, kind, space from sessions" --repo my-repo` or `ccm sessions find 'retry' --by workspace`.

Sessions an agent started with `ccm session spawn` are `spawned_worker` rows in `children` and count under the session at the top of their chain of spawns. The other views leave them out unless you pass `--workers` or name one with `--session`.

`ccm sessions schema` prints the views a query can read, `ccm sessions report` lists the saved queries, and `ccm sessions cache --drop` removes the cache.

## Run live sessions

The live verbs start the installed `claude`, `agy` or `codex` headless, behind one per-user daemon (`ccm _daemon`) that the first verb starts over a Unix socket and that exits a minute after its last session. The sessions they write are ordinary ones, so `ccm session read` and `ccm sessions` read them like any other.

```bash
ID=$(ccm session spawn --provider claude --model opus --cwd /abs/path 'Fix the failing test')
ccm session wait "$ID"          # 0 turn ended, 2 it asks, 3 it failed, 124 quiet or --timeout
ccm session answer "$ID" "$REQUEST" 1   # $REQUEST: the request id wait printed
ccm session send "$ID" 'Now add a regression test'
ccm session watch "$ID"         # follow its tool calls and replies
ccm session stop "$ID"          # interrupt the running turn; between turns, end its background work
ccm session ls                  # workspace labels or folders for sessions the daemon knows
ccm session close "$ID"         # end its host; files are never deleted
```

`$CCM_ORCH_RUNTIME_DIR` moves the daemon's socket (default: `ccm-<uid>` in the temp dir).
