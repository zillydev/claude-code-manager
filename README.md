# claude-code-manager

A desktop app for browsing, searching, branching, and resuming [Claude Code](https://claude.com/claude-code) sessions.

Claude Code stores every session as a JSON-lines file under `~/.claude/projects/<encoded-cwd>/<uuid>.jsonl`, linked into a tree by `parentUuid`. That format is great for the CLI and awkward for everything else: you can't easily find the session where you solved something, fork a conversation before it went sideways, or trim a bloated context. This reads those files directly and gives you a real interface over them.

> **Safety first:** every fork writes a **new** session file. Your original transcripts are never mutated.

## What it does

**Browse & read**
- Session list across all projects — title, project, token cost, last activity — with project, tag, and time filters, and live status dots for sessions Claude is mid-turn on or that are waiting on you.
- Rendered transcript: merged assistant turns, GFM markdown, syntax-highlighted code, expandable tool calls with full input/output, attached and tool-returned images, and a **Compact** mode that collapses tool churn to just the prompts and replies.
- Renders pre-compaction history: a compacted session's earlier trees are shown with segment dividers instead of silently disappearing.

**Search**
- **In-session find** (⌘F) — a Zed-style bar with case / whole-word / regex toggles, an optional pass over collapsed tool calls and results, match highlighting in place, and an overview ruler marking every hit in the scroll gutter.
- **Global find** (⌘⇧F) — Discord-style search across every session with operators: `in:` `from:` `before:` `after:` `tag:` `tool:` `has:link` `is:bookmarked` `session:`. Results are newest-first cards with highlighted excerpts; clicking one opens that session at that message.
- **Bookmarks** — flag any message, then browse or query them across sessions.

**Branch (copy-on-edit, always)**
- **Fork from any message** into a new resumable session. The fork is a verbatim copy of the file up to that point — nothing is flattened or trimmed — so abandoned branches and pre-compaction history come along, and Claude resumes it exactly as it stood.

**Organize**
- Tags (colored, global, archivable), a local alias (a rename that doesn't touch Claude's own files), and per-session notes. Stored separately from the `.jsonl`.

**Live terminal**
- A built-in terminal tab runs the real `claude --resume <session>` in a PTY, so you can read a session and continue it in the same window. One terminal per session, app-wide, so two processes can never corrupt the same file.

**Lineage**
- Fork/copy relationships are detected (including Claude's own background session copies) and shown as an explorable tree.

**Antigravity CLI sessions**
- Sessions from [Antigravity CLI](https://antigravity.google) (`agy`, under `~/.gemini/antigravity-cli`) are listed beside Claude Code's and open as the same kind of transcript, with their titles, projects, fork links and status dots. Search, bookmarks, tags, notes and the lineage tree work on them, the terminal tab runs `agy` on them, and they fork from any turn. Deleting one is permanent, since `agy` keeps no trash.

## Requirements

- **macOS** (the app ships as a macOS bundle)
- [Rust](https://rustup.rs) (stable)
- [Node.js](https://nodejs.org) 20+ (for the app's frontend)
- [Claude Code](https://claude.com/claude-code) — this reads the sessions it writes
- [`cargo-tauri`](https://tauri.app) for the desktop app: `cargo install tauri-cli --version '^2'`

## Install

### Homebrew (recommended)

```bash
brew tap zillydev/tap
brew trust zillydev/tap
brew install --cask claude-code-manager
```

`brew trust` is needed because Homebrew won't load casks from a third-party tap until you trust it.

The cask clears the quarantine flag for you (see the note below on signing), so the app opens straight away. `brew upgrade --cask claude-code-manager` updates it; `brew uninstall --cask --zap claude-code-manager` removes it along with its config.

### Download a release

Grab the universal macOS `.dmg` (Apple Silicon + Intel) from [Releases](https://github.com/zillydev/claude-code-manager/releases), then drag the app to `/Applications`.

Release builds are **not signed or notarized by Apple** (that needs a paid Apple Developer account), so Gatekeeper blocks them on first launch. Clear the quarantine attribute once:

```bash
xattr -cr "/Applications/Claude Code Manager.app"
```

(Or right-click the app → **Open** → **Open**.)

### Or build from source

Building locally produces no quarantine attribute, so there's nothing to clear:

```bash
git clone https://github.com/zillydev/claude-code-manager.git
cd claude-code-manager
make install
```

`make install` builds the macOS app and installs it to `/Applications`. Other entry points:

| | |
| --- | --- |
| `make dev` | run the app in dev mode (Vite HMR; `PORT=3000` to change port) |
| `make app` | build the `.app`/`.dmg` bundle without installing |
| `make build` | compile everything (no bundle) — the CI check |
| `make test` | run the Rust test suite |

## Configuration

Settings and session metadata live in a JSON config directory, resolved in order:

1. `$CLAUDE_CODE_MANAGER_CONFIG_DIR`
2. `$XDG_CONFIG_HOME/claude-code-manager`
3. `~/.config/claude-code-manager`

- `config.json` — theme, typography, density, and behavior defaults.
- `session-meta.json` — your tags, aliases, notes, and bookmarks, keyed by session id.
- `session-status.json` — live session state, written only while **Publish session status** is enabled in Settings (see below).

Claude Code's own files under `~/.claude/` are never written to by these.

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

`state` is ccm's opinion — `running` (Claude is mid-turn), `unread` (your turn, and newer than the last time you opened it), `idle` (seen) — while `awaiting_input` and `last_event_at` are the raw facts, so a consumer can apply its own rules. For a session ccm hosts, `unread` also covers Claude sitting on a question: Claude Code records a question only once it is answered, so `awaiting_input` is still `false` and `last_event_at` is still your own prompt — ccm dates that wait from the moment the terminal went quiet instead. `window` is the macOS window id (the same integer yabai and similar tools use) when ccm is running that session in a terminal tab, `null` otherwise; `hosted` says which. `provider` is the tool the session belongs to: `claude` or `agy`. Only sessions that are running, unread, or hosted appear.

A **dev build writes `session-status.dev.json` instead**, so running `make dev` next to the installed app leaves the real file — and whatever polls it — alone.

State is derived from the session files themselves — the same 3s poller behind the sidebar's status dots — so it self-corrects and can't be stranded the way Claude Code hook-driven state can. The file is replaced atomically, rewritten only when the contents change, and removed when publishing is switched off or the app exits, so a stale snapshot never outlives the app.

## Skills

A [Claude Code skill](https://docs.claude.com/en/docs/claude-code/skills) ships in [`skills/`](skills/), driving the CLI:

- **`session-read`** — answer any question about a session from its id (or about a range from two message ids) without loading the transcript: size it, then read only the turns, tool calls or search hits needed. A session too long for one context is read in chunks by a workflow that ships with the skill. It also answers questions across sessions (what keeps failing, what you keep typing or correcting, how something was done before) with the `ccm sessions` commands.

To use it, symlink it into your skills directory and make the binary reachable:

```bash
ln -s "$PWD/skills/session-read" ~/.claude/skills/session-read
cargo install --path crates/cli
```

The `cargo install` puts the binary on your PATH under two names, `ccm` and `claude-code-manager`, which is what the skill calls. It reads Claude Code and Antigravity CLI sessions alike, and is useful without the skill too:

```bash
ccm session info <session-id>              # how big it is, and which command to read it with
ccm session outline <session-id>           # one entry per prompt and per reply
ccm session find <session-id> 'E0308'      # search prose, tool inputs and tool results
ccm session show <session-id> 8fa93966.4   # one tool call's whole input and result
```

`ccm sessions` asks across every Claude Code and Antigravity CLI session at once. It keeps each session's turns, tool calls and harness events in a SQLite store in your cache directory, re-reads only the sessions whose files changed, and leaves out the turns a fork or resume copied from another session, so nothing is counted twice:

```bash
ccm sessions list --project my-repo --since 30d    # the sessions in scope: last active, prompts, calls, failures
ccm sessions report failures                       # failed calls by tool or program and error, with addresses to open
ccm sessions find 'force-push' --since 90d         # the same search as `session find`, over every session in scope
ccm sessions prompts --after-interrupt             # what you typed after stopping the agent
ccm sessions sql "select provider, program, count(*) n from commands group by 1, 2 order by n desc limit 10"
ccm sessions report failures --provider agy        # one CLI's sessions only
```

`ccm sessions schema` prints the views a query can read, and `ccm sessions report` lists the saved queries. The store is a cache of the transcripts: `ccm sessions cache --drop` removes it and the next command builds it again.

## Architecture

A Cargo workspace. All session logic lives in `core`, so the app and the CLI can't drift — and another front-end can be added without touching it:

| Crate | What it is |
| --- | --- |
| `crates/core` | Parsing, tree/lineage resolution, rendering, search, the copy-on-edit write pipeline |
| `crates/app` | Tauri 2 desktop app; React 19 + TypeScript + Tailwind frontend |
| `crates/query` | The cross-session store: every session's rows in SQLite, synced per file, with the views, reports and search behind `ccm sessions` |
| `crates/cli` | The `claude-code-manager` binary (`ccm`) — read-only `session` and `sessions` commands, driven by the `session-read` skill |

[`CHANGELOG.md`](CHANGELOG.md) is what changed in each release; [`FEATURES.md`](FEATURES.md) is the living catalog of what exists, with each entry linking to its design doc in [`docs/specs/`](docs/specs/).

## Development

```bash
cargo test
cargo clippy --workspace --all-targets
```

```bash
cd crates/app/frontend
npx tsc --noEmit && npx vitest run
```

CI runs exactly these: the Rust tests, clippy with `-D warnings`, and the frontend typecheck + tests.

The codebase is deliberately hand-formatted, so `cargo fmt` is **not** enforced.

### Cutting a release

Version lives in `crates/app/tauri.conf.json` (the bundle version) and the three `crates/*/Cargo.toml`. Bump them together, then tag:

```bash
git tag v0.2.0 && git push origin v0.2.0
```

That triggers [`release.yml`](.github/workflows/release.yml), which builds a universal macOS bundle and publishes it. The workflow refuses to run if the tag doesn't match the version in `tauri.conf.json`, so a release can't ship a mislabelled `.dmg`.

To sign and notarize instead of shipping unsigned, add the `APPLE_*` repo secrets listed in that workflow (requires a paid Apple Developer account); no workflow changes are needed.

## License

[MIT](LICENSE)
