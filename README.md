# claude-code-manager

A native macOS app for browsing, searching, branching, and continuing [Claude Code](https://claude.com/claude-code), [Antigravity CLI](https://antigravity.google), Codex CLI and OpenCode sessions, written in Rust on the [Rune](https://github.com/anomalyco/rune) UI toolkit.

Claude Code stores every session as a JSON-lines file under `~/.claude/projects/<encoded-cwd>/<uuid>.jsonl`, linked into a tree by `parentUuid`. That format is great for the CLI and awkward for everything else: you can't easily find the session where you solved something, fork a conversation before it went sideways, or trim a bloated context. This reads those files directly and gives you a real interface over them.

> **Safety first:** every fork writes a **new** session file. Your original transcripts are never mutated.

## The `ccm` CLI on its own (macOS and Linux)

The repo also ships `ccm`, a standalone command line tool that manages spaces, workspaces, repos, knowledge-base notes, todos, and pre-tool agent hooks, reads Claude Code, Antigravity CLI, Codex CLI and OpenCode sessions without loading their files, queries across all of them, and spawns and steers live ones. It needs neither the app nor Rune, only [Rust](https://rustup.rs):

```bash
cargo install --git https://github.com/zillydev/claude-code-manager --locked claude-code-manager-cli
npx skills add zillydev/claude-code-manager   # the session-read and session-run skills that drive it
```

See [`crates/cli/README.md`](crates/cli/README.md) for its commands, and [Skills](#skills) for installing the skills by hand.

## What it does

**Browse & read**
- Session list across all projects — title, project, token cost, last activity — with project, tag, and time filters, and live status dots for sessions Claude is mid-turn on or that are waiting on you.
- Rendered transcript: merged assistant turns, GFM markdown, syntax-highlighted code, Mermaid diagrams, expandable tool calls with full input/output, and attached and tool-returned images.
- Renders pre-compaction history: a compacted session's earlier trees are shown with segment dividers instead of silently disappearing.

**Search**
- **In-session find** (⌘F) — a Zed-style bar with case / whole-word / regex toggles, an optional pass over collapsed tool calls and results, match highlighting in place, and an overview ruler marking every hit in the scroll gutter.
- **Global find** (⌘⇧F) — Discord-style search across every session with operators: `in:` `from:` `before:` `after:` `tag:` `tool:` `has:link` `is:bookmarked` `session:` `provider:`. Results are newest-first cards with highlighted excerpts; clicking one opens that session at that message.
- **Bookmarks** — flag any message, then browse or query them across sessions.

**Branch (copy-on-edit, always)**
- **Fork from any message** into a new resumable session. The fork is a verbatim copy of the file up to that point — nothing is flattened or trimmed — so abandoned branches and pre-compaction history come along, and Claude resumes it exactly as it stood.

**Organize**
- **Spaces, workspaces, repos, kb, todos & guards** — register spaces backed by a harness repo (`ccm space`), create permanent UUID workspaces with typed templates and rules (`ccm workspace`), open read-only snapshots or linked worktrees and land personal branches (`ccm repo`), search and land validated knowledge-base notes (`ccm kb`), track repo/workspace/space todos (`ccm todo`), and enforce workspace boundaries via pre-tool hooks for Claude Code, Antigravity CLI and Codex CLI (`ccm hook`).
- Tags (colored, global, archivable), a local alias (a rename that doesn't touch Claude's own files), and per-session notes. Stored separately from the `.jsonl`.

**Chat**
- A composer under an open session drives its CLI headless (`claude -p` over stream-json, `agy acp`, `codex app-server`, or HTTP + SSE to OpenCode's shared `opencode serve --service`), one host per session app-wide, so you read a session and continue it in the same window: questions and permissions as cards, queued messages, Stop, the `/` menu, and the model and effort shown and switched.

**Lineage**
- Fork/copy relationships are detected (including Claude's own background session copies) and shown as an explorable tree.

**Antigravity CLI sessions**
- Sessions from [Antigravity CLI](https://antigravity.google) (`agy`, under `~/.gemini/antigravity-cli`) are listed beside Claude Code's and open as the same kind of transcript, with their titles, projects, fork links and status dots. Search, bookmarks, tags, notes and the lineage tree work on them, the chat drives `agy` on them, and they fork from any turn. Deleting one is permanent, since `agy` keeps no trash.
- Codex CLI sessions (under `~/.codex`, or `$CODEX_HOME`) and OpenCode sessions (from `$OPENCODE_DB` or `~/.local/share/opencode/opencode.db`) are listed and chatted with the same way. Deleting a Codex or OpenCode session archives it.

## Requirements

- **macOS** 14+ (the app ships as a macOS bundle)
- [Rust](https://rustup.rs) via rustup: `client/rust-toolchain.toml` pins the app's toolchain, and the shared crates build on stable
- [Python](https://www.python.org) 3.13+ for `make lint` / `make test` (macOS's own `/usr/bin/python3` is older; put a newer `python3` first on `PATH`)
- [Claude Code](https://claude.com/claude-code), and `agy`, `codex` or `opencode` (or OpenCode Desktop) if you use them: the app reads the sessions they write and drives them

## Install

There are no prebuilt releases; build and install it from source:

```bash
git clone https://github.com/zillydev/claude-code-manager.git
cd claude-code-manager
make install
```

`make install` builds the release app as `client/build/Claude Code Manager.app` (bundle id `dev.zilly.claude-code-manager`), checks and signs it ad hoc, and swaps it into `/Applications/Claude Code Manager.app`. It refuses while that app runs, so quit it first. A locally built app carries no quarantine attribute, so Gatekeeper opens it without a prompt. Other entry points:

| | |
| --- | --- |
| `make app` | build the bundle without installing it |
| `make test` | every offline gate: lint, the shared crates' and scripts' tests, then the app's (`make test-client`) |
| `make test-live` | the app's and the session daemon's live tests against the installed `claude`, `agy`, `codex` and `opencode` (real model turns) |
| `make perf` | the app's frame-time and memory gates |
| `make help` | every target |

## Configuration

Settings and session metadata live in a JSON config directory, resolved in order:

1. `$CLAUDE_CODE_MANAGER_CONFIG_DIR`
2. `$XDG_CONFIG_HOME/claude-code-manager`
3. `~/.config/claude-code-manager`

- `config.json` — theme, typography, density, and behavior defaults.
- `session-meta.json` — your tags, aliases, notes, and bookmarks, keyed by session id.
- `session-status.json` — live session state, written only while **Publish session status** is enabled in Settings (see below).
- `registry.json` — registered spaces, repos, and workspaces (managed by `ccm space`, `ccm workspace`, and `ccm repo`).
- `todos.json` and `todo-attachments/` — repo, workspace, and space todos plus attached files (managed by `ccm todo`).
- `delivery/` — per-space and per-workspace manifests tracking generated rules, skills, and hook scripts written by `ccm space sync`.
- `hooks.jsonl` — append-only refusal log recorded by `ccm hook` (omits tool input and command text).
- `media/` — per-machine content-addressed archive of inline session images (512 MiB LRU cap).

Session metadata never writes to `~/.claude/`, while `ccm space sync` writes hooks under `~/.codex/` and generated rules, skills, and hooks inside registered spaces and workspaces.

## Session status for other tools

With **Publish session status** enabled (Settings → Integrations), ccm keeps `session-status.json` in the config directory current — a small, versioned snapshot other tools can poll:

```json
{
  "version": 1,
  "updated": 1787263639.0,
  "sessions": {
    "59a0dc6a-…": {
      "state": "running",
      "awaiting_input": false,
      "last_event_at": 1787263620,
      "cwd": "/path/to/project",
      "title": "…",
      "window": 61729,
      "hosted": true,
      "provider": "claude"
    }
  }
}
```

`state` is ccm's opinion — `running` (Claude is mid-turn), `unread` (your turn, and newer than what you have read: a session is read while the focused window shows the bottom of its transcript), `idle` (seen) — while `awaiting_input` and `last_event_at` are the raw facts, so a consumer can apply its own rules. For a session ccm hosts, `awaiting_input` is also `true` while its CLI waits on a question or a permission, which Claude Code writes to the session file only once it is answered. `window` is the macOS window id (the same integer yabai and similar tools use) of the session's host's home window, the one that last sent to it or answered it, `null` when the app hosts no CLI for it; `hosted` says which. `provider` is the tool the session belongs to: `claude`, `agy`, `codex` or `opencode`. Only sessions that are running, unread, or hosted appear.

A **dev build writes `session-status.dev.json` instead**, so a dev build running next to the installed app leaves the real file — and whatever polls it — alone.

State is derived from the session files and the app's own chat hosts — the same poller behind the sidebar's status dots — so it self-corrects and can't be stranded the way Claude Code hook-driven state can. The file is replaced atomically, rewritten only when the contents change, and removed when publishing is switched off or the app exits, so a stale snapshot never outlives the app.

## Skills

Skills ship in [`skills/`](skills/), driving the CLI:

- **`session-read`** — answer any question about a session from its id (or about a range from two message ids) without loading the transcript: size it, then read only the turns, tool calls or search hits needed. A session too long for one context is read in chunks by a workflow that ships with the skill. It also answers questions across sessions (what keeps failing, what you keep typing or correcting, how something was done before) with the `ccm sessions` commands.
- **`session-run`** — spawn, steer, wait on (at zero tokens), answer, watch, and close live Claude Code, Antigravity CLI, and Codex CLI sessions through `ccm session`.

Install the binary and the skills:

```bash
cargo install --git https://github.com/zillydev/claude-code-manager --locked claude-code-manager-cli
npx skills add zillydev/claude-code-manager                        # both skills
npx skills add zillydev/claude-code-manager --skill session-read   # or just one
```

From a checkout, `cargo install --path crates/cli --locked` builds the same binary, and symlinking works in place of `npx skills` (put `session-run` in `~/.gemini/config/skills/` instead of `~/.agents/skills/` if only Antigravity should orchestrate; inside a registered space, resolve the main copy with `ccm repo ls claude-code-manager --path`):

```bash
CCM_ROOT="$(ccm repo ls claude-code-manager --path)"   # or "$PWD" from a standalone checkout
ln -s "$CCM_ROOT/skills/session-read" ~/.agents/skills/session-read
ln -s "$CCM_ROOT/skills/session-run" ~/.gemini/config/skills/session-run
```

The binary is `ccm`, which is what the skills call. It reads Claude Code, Antigravity CLI and Codex CLI sessions alike, and is useful without the skills too:

```bash
ccm session info <session-id>              # how big it is, and which command to read it with
ccm session outline <session-id>           # one entry per prompt and per reply
ccm session find <session-id> 'E0308'      # search prose, tool inputs and tool results
ccm session show <session-id> 8fa93966.4   # one tool call's whole input and result
```

`ccm sessions` queries Claude Code, Antigravity CLI and Codex CLI sessions together. It keeps turns, tool calls and harness events in a local SQLite cache, reads changed sessions and counts copied fork or resume turns once.

```bash
ccm sessions list --repo my-repo --since 30d       # the sessions in scope: last active, prompts, calls, failures
ccm sessions report failures                       # failed calls by tool or program and error, with addresses to open
ccm sessions find 'force-push' --since 90d         # the same search as `session find`, over every session in scope
ccm sessions find 'force-push' --conversation --context 1 --sort recent --budget 1500
ccm sessions retro --repo my-repo --since 14d --budget 1500
ccm sessions report commands --program git --by provider
ccm sessions prompts --after-interrupt             # what you typed after stopping the agent
ccm sessions sql "select provider, program, count(*) n from commands group by 1, 2 order by n desc limit 10"
ccm sessions report failures --provider agy        # one CLI's sessions only
```

Save matching session IDs with `ccm sessions find 'force-push' --conversation --ids -o /absolute/path/selection`. Use `ccm sessions compare --session-file /absolute/path/selection --jsonl` to compare those sessions, or pass the same file to a report. Add `--tree` to `find` or `report failures` to include the selected sessions’ own child documents in full.

Sessions an agent started with `ccm session spawn` count under the session that owns them. Add `--workers` to list and query them as sessions of their own.

`ccm sessions schema` prints the views a query can read, and `ccm sessions report` lists the saved queries. The store is a cache of the transcripts: `ccm sessions cache --drop` removes it and the next command builds it again.

## Architecture

Two Cargo workspaces. All session logic lives in the shared crates, so the app and the CLI can't drift:

| Crate | What it is |
| --- | --- |
| `crates/core` | Parsing, tree/lineage resolution, rendering, search, copy-on-edit write pipeline, plus the registry, space/workspace/repo/kb/todo stores, rules delivery, and pre-tool guards |
| `crates/query` | The cross-session store: every session's rows in SQLite, synced per file, with the views, reports and search behind `ccm sessions` |
| `crates/orch` | Rune-free cross-CLI orchestration state machine and auto-started Unix-socket daemon (`ccm _daemon`) behind live `ccm session` verbs |
| `crates/cli` | The `ccm` binary — `space`, `workspace`, `repo`, `kb`, `todo`, and `hook` commands plus read-only/live `session` and `sessions` queries, driven by the `session-read` and `session-run` skills |
| `client/` | The app, its own workspace on a pinned Rune: `ccm-domain` (pure state machines), `ccm-core` (the backend over `crates/core` and the CLIs), `ccm-ui` (the Rune views) and `ccm-app` (the binary) — see [`client/README.md`](client/README.md) |

[`CHANGELOG.md`](CHANGELOG.md) is what changed in each release; [`FEATURES.md`](FEATURES.md) is the living catalog of what exists, with each entry linking to its design doc in [`docs/specs/`](docs/specs/).

## Development

`make test` runs every offline gate: `scripts/check` (the `checks.toml` rules), clippy and the tests of the shared crates, the scripts' own tests, then `make test-client` (the app's fmt, clippy, offline tests and headless app tests). CI runs the shared crates' clippy and tests on macOS and Linux, and the checker; the app's gates draw on the GPU, so they run locally. The app never opens a window under test: `client/scripts/app-tests.sh` runs it headless.

The shared crates are hand-formatted, so `cargo fmt` is not enforced there; the app's workspace is (`cd client && cargo fmt --check`).

## License

[MIT](LICENSE)
