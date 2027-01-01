---
name: session-run
description: Use when spawning a worker, forking a session to retry or branch from a turn, delegating to Claude Code, Antigravity (agy), Codex or OpenCode, waiting on or steering a live session, answering a worker's question/approval, or checking on live workers via `ccm session`. Pairs with `session-read` for transcript inspection.
---

# Running live sessions (`ccm session`)

Use `ccm`; if it is missing, tell the user to run `cargo install --git https://github.com/zillydev/claude-code-manager --locked claude-code-manager-cli` and stop.

Workers are ordinary native sessions backed by one shared, auto-started, idle-exiting Unix-socket daemon (`ccm _daemon`). Each works with `session-read` (`ccm session read` / `ccm sessions`) and, where `Claude Code Manager.app` is installed, appears there and opens at `claude-code-manager://session/<id>`.

Before starting new work, use `ccm workspace ls <text>` or `ccm workspace ls --repo <repo>`. If a workspace covers it, tell the user before starting a duplicate. `ccm workspace get [ref]` gives its path and running session IDs. Search its history with `ccm sessions list --workspace <ref>`. Combine `--repo` and `--space` to narrow the search.

## Control loop

```bash
ID=$(ccm session spawn --provider claude --model opus --effort high --cwd /abs/path - <<'EOF'
<brief>
EOF
)
# Sleep without polling: background `wait` when your harness supports it; otherwise pass `--timeout`
# shorter than your shell tool's limit and re-issue on exit 124 (level-triggered, safe to re-issue).
ccm session wait "$ID" --json
# Single-ID and multi-ID `wait --json` both return `sessions[]`. Inspect exit code AND every entry:
#   done      -> use the session's `read` command for the reply. If `background > 0`, run `wait --idle` before `close`
#   question  -> answer via `ccm session answer <id> <card.request> ...` (or escalate), then `wait` again
#   note      -> read Codex async note once; steer via `send --now` if needed, then `wait` again
#   failed / host_died -> check `failure` and `session-read` before sending a recovery prompt
#   quiet / timeout    -> check `open_tool`/`silent_ms` or `ls`; re-`wait` or `stop`
# Follow up in the same session (reuses warm host, or resumes cold after the 30m idle TTL):
ccm session send "$ID" - <<'EOF'
<follow-up>
EOF
ccm session wait "$ID" --json
# Close ONLY the sessions you spawned when done (never `close --all` — the daemon is shared):
ccm session close "$ID"
```

- **Waiting across harnesses:** Run `wait` as a background shell command when your harness wakes on completion (Agy `run_command` with `IsDaemon: false` and low `WaitMsBeforeAsync`; Claude Code background `Bash`). In Codex, run `wait` in a long-running `exec_command` and collect completion with `write_stdin` using a long yield (keep the shell process ID distinct from the native CCM session ID). Otherwise pass `--timeout` shorter than your shell ceiling and re-issue on `124`. Never poll `ls` in a loop, and avoid `set -e` around `wait` since exits `2`, `3`, and `124` are normal outcomes.
- **Nested waits:** An orchestrator blocked in its own `wait` looks silent from outside. When you wait on one, pass a longer `--quiet 30m` and `--timeout 90m`, or `--until-done` if someone else answers its questions, since that skips questions and notes.
- **Parallel fan-out:** Keep a shrinking active set of your spawned IDs. On multi-ID `wait`, aggregate exit priority is `2 > 3 > 124 > 0`, so always inspect every entry in `sessions[]`, drop finished/failed IDs from the next `wait`, and prefer default multi-ID `wait` over `--all` when you want to close or act on one-shot workers as soon as each finishes. To avoid zsh word-splitting bugs (zsh does not split unquoted `$IDS`), keep active IDs in a file (inline `# labels` and blank lines are ignored) or pipe them into `-`:

```bash
SCRATCH="$(ccm workspace get --path)/scratch" && mkdir -p "$SCRATCH"
IDS_FILE="$SCRATCH/active.ids"
: > "$IDS_FILE"
ID=$(ccm session spawn --provider claude --model opus --effort high --cwd /abs/workspace --file "$SCRATCH/a.md") && printf '%s # builder-a\n' "$ID" >> "$IDS_FILE" || echo "builder-a failed to spawn" >&2
ID=$(ccm session spawn --provider codex --model gpt-6.2-sol --effort xhigh --cwd /abs/workspace --file "$SCRATCH/b.md") && printf '%s # reviewer-b\n' "$ID" >> "$IDS_FILE" || echo "reviewer-b failed to spawn" >&2
ccm session wait --file "$IDS_FILE" --json
```

Check the exit status and inspect `sessions[]` before closing any worker. Default `wait` can return while other workers are still running, so never pass `active.ids` to `close`. Set `DONE_ID` to the full ID of a finished, idle worker you spawned, then run `printf '%s\n' "$DONE_ID" | ccm session close -`.

## Forking

```bash
# Try another approach from the prompt at turn 7, with everything the session knew before it:
FORK=$(ccm session fork "$ID" --before 7 --name "retry with sqlite") && ccm session send "$FORK" --file "$SCRATCH/retry.md"
ccm session wait "$FORK" --json
```

- **`--before <prompt>` replaces a prompt; `--at <prompt>` adds to it.** After `--at <prompt>` the prompt stays unanswered and the model sees it together with your next `send`. Codex and OpenCode cut only where a turn ended, so they take `--before <prompt>` alone; a refusal names the nearest turn that works.
- **Model and effort carry over** from the last reply kept, on the first `send` and later ones. To change them, name them on that `send`: `ccm session send "$FORK" --model M --effort E …`.
- **The fork is your worker by default**, as a spawned one is: nested under you in `ls` and in the app, and deleted with you. When the user wants a session of their own, pass `--no-parent`.
- **Same folder:** the fork works in its source's folder. Do not let both edit the same files at once.
- **`warning:` on stderr (`repairs` in `--json`)** means a mid-turn `--at` cut left a tool call without its result. Say in your next prompt whether to run it again.

## Verbs

| Command (`ccm session …`) | Notes |
|---|---|
| `spawn --provider <claude\|agy\|codex\|opencode> [--model M] [--effort E] [--cwd DIR] [--allow-unregistered] [--allow-worktree] [--parent ID] (--file F \| PROMPT \| -)` | Requires a nonempty prompt (`-`, `--file`, or arg). Waits for handshake, prints bare native ID to stdout (summary to stderr). When any space is registered, `--cwd` (default `.`, so omit it at the workspace root) must be an active workspace root (`ccm workspace get --path`, or `ccm workspace get <ref> --path` for another workspace); outside all spaces pass `--allow-unregistered`, and inside a linked git worktree also pass `--allow-worktree` (both checked before contacting the daemon). `--parent` defaults to the caller's own session (`OPENCODE_SESSION_ID` walking up to the top session, else `CCM_SESSION_ID`, `CLAUDE_CODE_SESSION_ID`, `ANTIGRAVITY_CONVERSATION_ID`, `CODEX_THREAD_ID`), so `spawn` records a Claude Code, Agy, Codex or OpenCode caller as the worker's parent (`parent` in `ls --json`) without it; `ls` nests workers under the caller when the caller is itself listed. For OpenCode, pass `--model <vendor>/<model>` from the service's listed models (and omit `--effort` or pass `default` to clear an override). |
| `fork <s> [--at T \| --before T] [--name TITLE] [--parent ID \| --no-parent]` | Copies a session up to a turn into a new one and prints its bare ID to stdout (where it ends to stderr). The copy is **cold**: `send` starts it, then `wait`. With no flag it ends after the last finished reply. `--at T` keeps through turn `T` (a number or ID from `ccm session outline`); `--before T` keeps what comes before it. The source is only read, so it can be running, yours included. It takes no prompt, model or folder. |
| `send <id> [--now] [--model M] [--effort E] (--file F \| PROMPT \| -)` | Requires a nonempty prompt. Resumes cold sessions transparently (follow with `wait` since cold resume errors surface there). Mid-turn: plain `send` queues on Claude/Codex/OpenCode and steers on Agy; `--now` interrupts Claude or steers Codex/OpenCode. |
| `wait (<id...> \| - \| --file F) [--all] [--idle] [--until-done] [--timeout D] [--quiet D]` | Level-triggered sleep (durations: `500ms`, `90s`, `5m`, `1h`, or bare seconds; `--quiet` defaults to `5m`). `-` reads whitespace/newline-separated IDs from stdin and `--file F` reads them from a file (`#` comments ignored, duplicates dropped). `--idle` waits for provider-reported background work too (asserted on Claude). |
| `answer <id> <req_id> [picks... \| --text T \| --stdin \| --answers JSON \| --allow \| --deny [--reason R] \| --dismiss]` | Use the exact host-qualified `card.request` from the latest `wait`. Multi-select uses comma-separated picks (`1,3`); multi-question cards take one pick per question in order; `--text`/`--stdin` answer question 1 only; `--answers` takes a JSON object keyed by question text/key. |
| `stop <id>` | Interrupts the active turn or, between turns, ends the background work it left, while keeping the session resumable (escalates to host kill after grace if ignored). |
| `close (<id...> \| - \| --file F)` | Ends warm host(s), freeing RAM and releasing the per-session lock so `Claude Code Manager.app` can attach. Accepts `-` (stdin) or `--file F` (`#` comments ignored, duplicates dropped). Never deletes session files. Never pass `--all` in shared workflows. |
| `ls [--live] [--limit N]` | Shows the session tree with workspace labels or folders, worker memory and free disk. `--live` keeps only warm hosts, including idle ones, and returns no rows offline. `--limit N` takes the first N matches in state order (questions first, then longest in each state). Zero shows only totals. The footer and JSON `omitted` count matches beyond the limit. Without a limit, all matches appear. Offline listings read the journal. |
| `watch [id...] [--tools-only]` | Streams live tool/step events (and assistant text unless `--tools-only`); stays open across turns until stopped. Never starts the daemon: with none running it exits `1` (`no ccm session daemon runs`). |

Every live verb accepts `--json` (returns JSON error envelopes on exit `1`; clap parse errors exit `64` on stderr). Use the `read` command from `wait` for the reported exchange. It starts at the saved prompt with `--from <turn>` and falls back to `--tail` if the prompt cannot be located. For just the latest reply use `ccm session read <id> --tail [-o FILE]`. Use `--tail 4` for the last four turns with tool calls. See the `session-read` skill for transcript options.

## Exit codes (`wait`)

| Exit | Means | Then |
|---|---|---|
| `0` | Turn finished (or interrupted via `stop`) | Use the reported `read` command for the exchange or `ccm session read <id> --tail` for just the reply. If `background > 0`, run `wait --idle` before closing. Otherwise `close` one-shots. |
| `2` | Blocking question/approval, or Codex async note | For a card, run `answer <id> <card.request> ...` (inspect grant options before `--allow`, which may pick allow-always); for a note, `send --now` or ignore; `wait` again |
| `3` | Turn failed, host died, or daemon died mid-turn (recovered on re-`wait`; never auto-replayed) | Check `failure` and `session-read` before deciding whether to `send` a recovery prompt |
| `124` | Silent for `--quiet` (default `5m`, fires once per interval) or `--timeout` passed; worker still running | Inspect `open_tool`/`silent_ms` or `ls`; re-`wait` or `stop` |
| `1` / `64` | `ccm` refused (unknown/ambiguous ID, bad model/effort, lock conflict, lost daemon) or bad CLI syntax | Fix the command, inspect `ls`, or re-`wait` if the daemon restarted |

## Traps

- **One milestone per worker:** a queued `send` runs only after the whole running turn ends, and `--now` steers (Codex) or interrupts (Claude) with that one prompt alone; never pre-queue future milestones behind an active turn.
- **No per-spawn sandbox flag:** `spawn` inherits provider/CCM defaults (no `--readonly` or `--permissions` flag). Read-only intent must be stated explicitly in the worker's brief.
- **Workspace folders.** With a registered space, spawn at the active workspace root: `ccm workspace get --path`, or `ccm workspace get <ref> --path` for another workspace. That root is outside any git repo, so the brief must name `worktrees/<repo>`, `read/<repo>@<sha>` or `scratch/<dir>`. Outside every space, `--allow-unregistered` permits an unregistered folder. A linked worktree also needs `--allow-worktree`.
- **Claude keeps its `cd`:** Claude Code's `Bash` tool carries the working directory into later calls. Tell Claude workers to use `git -C`, `make -C` or a subshell `(cd … && …)` instead of a bare `cd`, and never to stay inside `read/`.
- **Brief passing & full IDs:** Use stdin (`- <<'EOF'`) or `--file`. In a workspace, brief and ID files go in `scratch/` at its root; elsewhere use a temp dir, never the git working tree. Pass the full ID printed by `spawn` (Codex UUIDv7 IDs minted close together share their first 8 hex chars). Pass batch ID lists to `wait`/`close` via `-` or `--file` rather than unquoted `$IDS` (zsh does not word-split variables, and `wait`/`close` reject whitespace-containing non-path args). Shell variables do not persist across separate tool calls.
- **Claude notes:** For `--model`, use a listed alias (`opus`, `fable`) or its resolved ID. At handshake, `spawn` checks Claude's model list, falling back to cached models if Claude lists none. It rejects unlisted models (exit `1`) unless the list is empty. Claude can list a typo as a custom model, so the first turn may still fail (`wait` exits `3`). Under `wait --idle`, Claude may start a follow-up turn shortly after a background command completes—re-`wait` to capture it.
- **Session locks:** If `send` fails on a lock conflict, the session is warm in `Claude Code Manager.app` or another host; close it there before resuming.
