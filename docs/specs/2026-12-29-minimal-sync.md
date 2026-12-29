# Minimal sync

A space `S` is a registered root. A workspace `W` is the non-Git directory `S/w/<id>` where sessions start. The harness is the configuration repo in `S/repos/<harness>`. It defines workspace types called kinds, such as `feature` and `case`. A guard checks a tool request before execution.

## Files and skill discovery

All three clients read the user's `W/AGENTS.md` directly. Sync leaves workspace notes and templates alone. The presence of `skills/` in the harness determines the generated tree.

| Harness | Space outputs | Workspace outputs |
| --- | --- | --- |
| Without `skills/` (e.g. Personal) | `S/AGENTS.md` and empty `S/.ccm-space` | Zero generated files and zero per-workspace sync |
| With `skills/` (e.g. Emergent) | The same two files and `S/.claude/skills` → `../repos/<harness>/skills` | Only a plain directory `W/.agents/skills/` containing a copy of `harness/skills/*` |

Under `crates/core/src/registry/`, `sync/mod.rs::root_rules` combines `sync/instructions.md` and harness `rules.md` into `S/AGENTS.md`. The empty marker lets Codex discover that instruction file. Claude walks up to the space instructions and Claude skill link.

Codex and Antigravity share the workspace copy. A live `codex debug prompt-input` probe on 0.180.0 listed each skill twice with a second link at `S/.agents/skills` and once with the workspace copy alone. Antigravity 1.6.4 ignores external workspace links, external `skills.json` entries and parent skills. Keep its tool access scoped to W.

Use `copy_skills` with its containment, depth and disposable-file checks. Stage the complete directory and publish it atomically through `sync/managed.rs::Outputs`. Preserve user additions and report conflicts. Workspace creation and unarchive populate skills. Harness land and `ccm space sync` reconcile root files and active skill copies, including stale owned copies when a harness drops skills. Keep `drop_stale_links` and Git guard checks independent of guidance delivery.

## Repo instruction pointers

Extend `sync/mod.rs::repo_rules` with the `.claude/CLAUDE.md` fallback for repos such as `xllm`. For each real `worktrees/<dir>`, including `--as` checkouts, select the first safe file in order, `AGENTS.md`, `CLAUDE.md`, then `.claude/CLAUDE.md`. Reject redirected worktree roots and paths escaping the checkout. Sort by directory and escape control characters.

Startup hooks list workspace-relative paths with lines such as “Read `worktrees/api/AGENTS.md` before changing this repo.” Omit missing files. For a launch inside a checkout, also point to the space and workspace instructions because a nested `CLAUDE.md` can hide both from Claude. A shell command can precede Claude's first `Read`.

`ccm repo add` prints one line on stderr for the opened checkout using the same resolver, identifying the checkout if it lacks instructions. Preserve path and JSON stdout. Keep the kind source path printed by `set-kind`.

Delete `sync/rules.rs`, the `apply_rules`, `rules_only` and `keep_other_outputs` paths in `sync/managed.rs`, and repo body inlining in `session_context`. Remove all six `refresh_repo_rules` calls.

| Operation | Source under `crates/` |
| --- | --- |
| Repo list | `core/src/registry/catalog.rs` |
| Repo read | `core/src/registry/open.rs` |
| Repo archive/unarchive | `cli/src/registry/repo.rs` |
| Codex session start | `core/src/registry/sync/mod.rs` |
| Allowed tool call | `core/src/registry/guard/mod.rs` |
| Session spawn admission | `cli/src/live/input.rs` |

Remove workspace guidance delivery from repo add, removal, ordinary land, KB land and `set-kind`. Sync handles interrupted delivery outside the hook path.

## Global hooks and settings

Generalize the installer in `sync/codex.rs`. Install `ccm-guard.sh` and `ccm-roots.sh` beside each client's global file before registering its constant `PreToolUse` command for every tool. Record scripts in `delivery/<client>.json` and refresh the roots on space add/remove. Keep the independent Git `pre-commit` guard on main copies.

| Client | CCM ownership |
| --- | --- |
| Claude Code | Only recognized commands in `hooks.PreToolUse`, `hooks.SessionStart` and `hooks.SubagentStart` in `~/.claude/settings.json` |
| Antigravity (`agy`) | Only `ccm-guards` and `ccm-context` in `~/.gemini/config/hooks.json`. These user hooks run independently of plugins at top level, in `invoke_subagent` and in native `/swarm` workers. |
| Codex | Preserve both definitions and their positions in `~/.codex/hooks.json`, including byte-identical `guard()` and `COMMAND` text and `additionalContextLimit: 20000`, to preserve `/hooks` trust hashes. |

Both CCM's `json_file::locked` and `dotfiles/agents/sync.py`'s `_sync_json_overlay` hold an exclusive `flock(2)` on `~/.claude/settings.json.lock` across read, merge and atomic replacement. Python's `fcntl.flock` matches Rust's `File::lock`. The record locks from `fcntl.lockf` are incompatible. Preserve unrelated entries and permissions, reject malformed JSON, reread before rename and retry from fresh bytes on conflict. Create missing files exclusively.

`dotfiles/agents/claude/settings.overlay.json` sets `autoMemoryEnabled: false` for all projects. A unit test bans `hooks` in this overlay. Ordinary non-hook CCM commands restore missing owned entries. `ccm space doctor` checks the merged files, scripts, marker configuration and Codex hook approval via `sync/trust.rs`, and reports the repair. Alternate homes require their own hook installation.

## Guard decisions and failures

In `guard/mod.rs::decide`, remove the `Client::Codex` condition on the outside-space launch exemption. Skip only `agent-cwd` for sessions outside registered spaces. Inside, launches require an active workspace root. Keep protected-file, store, main-copy, snapshot and removal checks everywhere.

In `Call::parse` and `crates/cli/src/registry/hook.rs`, separate launch scope from effective working directory. Claude's `CLAUDE_PROJECT_DIR` stays fixed across `cd` and background children. Use it for session and outage scope, falling back to event `cwd`. Resolve relative tool paths against event `cwd` plus tool overrides. Codex uses the hook process directory for launch scope.

A completed policy decision, including a refusal, returns the client's normal response with exit 0 in JSON mode. On any guard error, `ccm hook pre-tool-use` exits non-zero without a decision. Name the failing input or space and the repair on stderr and in the log, without logging the request.

The constant command falls back to `ccm-roots.sh` for every error, including malformed events, missing or corrupt `registry.json`, unreadable committed `space.toml`, missing CCM, crashes and timeouts. Match the canonical session directory against the last installed space roots at directory boundaries. Deny inside a space and allow outside. If scope cannot be established or the fallback itself fails, emit the client's denial. Keep the internal timeout shorter than the client deadline.

Antigravity runs hooks from `~/.gemini/config` and fails open on errors, invalid JSON or timeout. Capture stdin once and replay it to the guard and fallback as needed. Extract top-level `cwd` and `decision` strings with `/usr/bin/plutil` on macOS and `python3` with the JSON standard library on Linux. Claude uses the same extractor when `CLAUDE_PROJECT_DIR` is empty. Never use `pwd -P` or text matching that can select a tool argument's nested `"cwd"`. Return a single valid decision with exit 0, including `{"decision":"deny","reason":"..."}` for an in-space outage.

## Startup context

`RegistryStore::session_context` resolves the active workspace by canonical session path and emits nothing elsewhere. Antigravity can supply `workspacePaths[0]` if startup `cwd` is absent. Read optional `kinds/<kind>/rules.md` under the harness lock. Serialize each client's missing layers in `crates/cli/src/registry/hook.rs`. Claude and Codex use `hookSpecificOutput.additionalContext` with the matching `hookEventName`.

### Claude Code 2.1.358

`ccm hook session-start claude` supplies kind rules and repo pointers on `SessionStart` for `startup`, `clear` and `compact`, and on `SubagentStart`. Skip `resume`. Claude spills to a preview above 10,000 characters. Limit the full message to 9,000 characters and lint each kind's `rules.md` at 6,000 characters maximum. On overflow replace the pointer list with one line, “Read the instruction file in each `worktrees/<dir>` before changing that repo.”

### Codex 0.180.0

Dotfiles sets `project_root_markers = [".git", ".ccm-space"]` in `~/.codex/config.toml`. Fresh children also discover `S/AGENTS.md` without startup hook context. `ccm hook codex-session-start` skips `"source": "resume"` and supplies kind rules and repo pointers. Include space rules if the marker or configuration is absent or a nearer Git root blocks discovery.

Accepting Codex's folder prompt trusts S and enables sibling project configuration without expanding writable roots. Explicit W-only trust leaves sibling configuration disabled.

### Antigravity 1.6.4

`ccm hook session-start agy` emits `{"injectSteps":[{"systemMessage":{"systemMessage":"..."}}]}` with space rules, kind rules and repo pointers. A live probe delivered 11,738 bytes intact and retained one copy on resume. The largest real payload is about 12.7 KB with 8,112 bytes of Emergent space rules, 3,460 bytes of case rules and roughly 14 pointers. If the client caps delivery, drop pointers first and preserve both rule layers.

## Google Workspace skills

- As a standalone dotfiles change, `agents/sync.py` links `~/.agents/skills/g*` → `~/.gemini/config/plugins/g*/skills/g*` for installed Google Workspace plugins. Codex reads these links and Claude inherits them through `~/.claude/skills/`.
- Antigravity 1.6.4 deduplicates by realpath (six listed, zero duplicates). Document the links and worker hook coverage in `dotfiles/AGENTS.md` and `agents/agy/rules/swarm.md`.

## Migration

Use two landings and the existing `Outputs` ownership records. Both guards enforce during the overlap. The extra check costs about 15 ms and keeps running sessions covered without new runtime state.

**Landing 1.** Sync installs and verifies global hooks and scripts first. On failure stop before touching any workspace. For each active workspace emit only the following files, plus the plain `W/.agents/skills/` copy when the harness has skills.

- `.claude/settings.json`, `.claude/ccm-guard.sh` and `.agents/ccm-guard.sh`
- `.agents/plugins/<space>/plugin.json` and `.agents/plugins/<space>/hooks.json`

Exchange the owned workspace skills link for the staged copy before replacing the plugin directory. Let `Outputs` remove stale `.agents/rules/<repo>.md`, `.claude/rules/<kind>.md`, `.claude/skills` and plugin rules and skills. Preserve and report user edits. Omit `S/.agents/skills` from `root_rules` so `Outputs` removes the owned link. For harnesses with skills, publish `S/.claude/skills` atomically in the same sync once active workspace Claude links are gone.

**Landing 2.** Once older sessions close, delete the workspace guard outputs from the build in a follow-up commit. The next sync cleans active workspaces, including those without harness skills. Clean archived workspaces on `unarchive`. Check for edited registrations before cleanup so every referenced script remains available.

## Verification

- Assert exact space and workspace trees with and without harness skills, zero guidance writes on the six removed triggers and an idempotent second sync. Every registered hook command that names a script must reference an existing file.
- Run registered guards in disposable homes from W, S, a main copy and an unrelated directory with CCM available, missing and timed out. Check inside denial and outside allowance on failures.
- Inject one settings conflict per writer. Verify both writers preserve unrelated edits and hook entries.
- In a live Antigravity session verify the full 12.7 KB payload through its final pointer and one actual tool denial. Manually verify native `/swarm` context and denial once at landing.
