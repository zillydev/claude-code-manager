# `ccm session fork`

## Problem

The app forks a session from any turn (**Fork from here**), but an agent or a shell cannot. An agent that wants to retry a prompt, try two approaches from one point or hand a worker everything a session learned has to spawn a fresh session and brief it again. Calling a CLI's own fork does not help: none cuts at a chosen turn from its command line, and no fork goes on with the model its source ran on.

## Non-goals

- Sending a prompt with the fork, or choosing its model, folder or CLI: `fork` copies, `ccm session send` starts.
- Cutting inside a turn (`<turn>.<k>`), forking a subagent or a workflow, or forking on another machine.
- `/btw`, split or promote roles, and pulling turns from one session into another.
- Titling a fork ahead of its first turn: `--name` names it, else it is titled as the app's forks are.

## CLI

```
ccm session fork <session> [--at <TURN> | --before <TURN>] [--name <TITLE>] [--parent <ID> | --no-parent] [--json]
```

- `<TURN>` is a turn's number or ID as `ccm session outline`, `prompts` and `find` print it.
- **stdout** is the new session's bare ID, as for `spawn`. **stderr** is `forked <src> through #n <id> (<provider>, cold); next: ccm session send <new> ...`, then `warning: <repair>` per repair.
- **`--json`** prints one line and nothing on stderr: `{"type":"forked","session","from","provider","turn","turn_id","repairs":[]}`.
- A refusal exits 1 (`{"type":"error",…}` under `--json`); a command line `ccm` cannot read exits 64. A blank `--name` is refused before anything is made.
- `--parent` defaults to the calling session, found as `spawn` finds it. `--no-parent` keeps the fork a session of its own.

## Where a fork can end

Each reader turn carries `fork`, what its CLI takes to cut just after it: a message's uuid (Claude, agy), a Codex turn's id, or the uuid of the `idle` row that ends an OpenCode turn. `None` means the CLI cannot cut there. `reader::fork` resolves an address to one, purely over the `Doc`.

| Asked | Claude Code, Antigravity CLI | Codex CLI, OpenCode |
|---|---|---|
| no flag | the last finished reply, and what the user ran by hand after it (`!`, a local command) | the last finished or stopped turn |
| no flag, source mid-turn | the running turn is left out | same |
| `--at <reply>` | through the end of the reply `outline` shows under that ID, its results included | through that turn |
| `--at <running reply>` | allowed; an open call is reported as a repair | refused: the turn has not finished |
| `--at <prompt>` | the fork ends unanswered; the next `send` adds to that prompt | refused, naming `--before` |
| `--before <prompt>` | everything before it | same |
| `--before` a turn whose cut would drop another prompt or reply | cannot happen | refused, naming the nearest cut |
| `--before` the first turn | refused, naming `ccm session spawn` | same; a Codex fork names its parent, which holds the turns before |

A reply is finished when its last line says so: Claude's `stop_reason` other than `tool_use` or `pause_turn`, an agy step that calls nothing, a Codex turn that completed or aborted, an OpenCode `idle` row. A stop or an API error right after a reply ends it too.

## What a fork goes on with

Observed on `claude` 2.1.358, `agy` 1.6.7 and `codex` 0.180.0, resuming a fork with no model named:

- **Model and effort are lost** on all three: Claude and agy fall back to their configured default on any resume that names none, and Codex's `thread/fork` stamps its default into the copy. So the model and effort of the last reply kept are recorded with the fork, passed to `thread/fork`, and given to the CLI by the fork's first `send`. A model named on that `send` replaces both: Codex stores the level with the copy and restores it on a resume, so a model wanted with no effort is named on `thread/resume`, which has Codex take its own default.
- **The folder is kept**, by Codex too, which records its source's `cwd` when given none.
- **An unanswered prompt resumes**, and the model sees it and the next one. Claude puts its own `No response requested.` between them.
- **An open call resumes.** Claude's copy closes it with a synthetic result (`closed_trailing_tool_use`). agy cancels a call that was running and leaves out one with no step, so its copy says `open_trailing_tool_use`.

OpenCode is UNVERIFIED live: it is covered by its store fixtures and scripted drivers only. It keeps a session's settings itself, so only the fork's first start names a model.

## Daemon

- `fork` always goes through the daemon: `Request::Fork`, line protocol 5. A client that finds an older daemon names it and `ccm daemon reload` rather than sending a request it cannot read.
- Reading the source and copying it run on a thread of their own (`daemon/run/fork.rs`); the loop hears back through `Msg::Forked`. Until then the daemon neither exits idle nor hands over to a reload, which is refused. A client that leaves does not undo the copy, so it is recorded all the same.
- The source is only read. Its session lock is neither taken nor asked for, so it may be live anywhere, mid-turn included, and it is not added to `ls`.
- The source's folder passes `admit_session`, so an archived workspace takes no fork. `spawn`'s folder rules do not apply: the fork inherits the folder.
- `Entry::Forked` holds the source, provider, folder, parent, model and effort, and whether they are still to be given to its first start: the app can have run the copy by then. It is journaled before the reply, so `send`, `ls` and `wait` work at once, offline and after a restart. Its parent goes to `spawn-parents.json` as a spawn's does.
- A fork is never repeated: each call makes a copy.

## Shared with the app

`ccm-core`'s `real/fork.rs` is the one path for the app's forks and the daemon's: the copy, then its source's tags (not its alias, note or bookmarks), the name, the refreshed list and the pinned images. A name or tag that cannot be saved is a repair, since failing would lose the new ID. A daemon that does this offers `fork_tags` in its `Welcome`; for a machine whose daemon does not, the app sets the tags itself.

## Verification

- `crates/core`: `reader/fork/tests.rs` (tables over all four CLIs, then each CLI's own files) and `store/agy/fork.rs` (open calls).
- `client/crates/ccm-core`: `tests/offline/backend/commands.rs` (tags), `codex/native.rs` (what `thread/fork` is sent, a held thread's wording); `ccm-ui`'s fork tests on the real backend, one on a remote with and without `fork_tags`.
- `crates/orch`: `machine/tests/fork.rs` (model, effort, owner, restart), `tests/offline/fork.rs` (the daemon over its socket).
- `crates/cli/tests/live/fork.rs`: the real `ccm`.
- `make test-live`: `<cli>_session_fork` forks a live source on a non-default model, resumes the copy and checks its model, effort and memory.
