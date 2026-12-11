# Behavioral contract: read-only Codex sessions in `ccm`

Scope: `crates/core`, `crates/query`, `crates/cli`, `skills/session-read`; no GUI (`crates/app`, `client/`) changes. Evidence: 19 real rollouts under `~/.codex/sessions` and 5 captured in a throwaway `CODEX_HOME` (`capture/` beside this file), Codex CLI 0.174.0, 2026-12-07.

## 0. What is read

- **Files:** `<codex>/sessions/YYYY/MM/DD/rollout-<local time>-<uuid>.jsonl` and `<codex>/session_index.jsonl` (titles). `state_5.sqlite`, `thread_history_1.sqlite` and `history.jsonl` are never opened.
- **Lines:** `session_meta`, `turn_context`, `token_usage_record`, `event_msg` of type `task_started`, `task_complete`, `turn_aborted` or `item_completed`, raw calls other than `exec` and `wait`, and `agent_message`. Every other line, and any unknown kind, is skipped without error.
- **Turns:** each `UserMessage` item is a `user` turn (id = the item's id). The items after it, up to the next prompt, are one `assistant` turn (id = Codex's `turn_id`): `AgentMessage` text in order, reasoning summaries as notes (`--detail full` only), calls in completion order. A second assistant part in the same Codex turn (a mid-turn prompt) has no id and is addressed by number.

## 1. Flags, env vars, ids

- **Root:** `--codex-root <PATH>` (before `session` / `sessions`), else `$CODEX_HOME`, else `~/.codex`. Naming any root flag leaves out every provider whose root is not named by flag or env var.
- **Provider:** `--provider claude|agy|codex`; the scope header reads `(22 claude · 19 agy · 19 codex)`; `sessions cache` prints a `codex` root line.
- **`<s>`:** the UUID ending the rollout's file name (equal to `session_meta.id`), a unique 4+ character prefix, or the rollout's path. All roots are searched together; a prefix shared across CLIs is the existing "matches 2 sessions" error.
- **Short ids:** Codex ids are UUIDv7, so ids made within about 65 seconds share 8 characters. The shortest-unique-prefix rule applies (`01a24cfb-c`); turn ids print at 11 characters (`01a24c57-76`).
- **Child `<s>`:** `<session>/<task name>` (`01a24d63/child`, nested `01a24d63/child/grand`), or the child's id prefix.

## 2. Tool to `op`

The model's raw calls are `exec` (a JavaScript script that fans out to inner tools) and `wait`. A call in `ccm` is one completed item, named after the inner tool.

| Codex record | `tool` | `op` | Input | Result, `is_error` |
|---|---|---|---|---|
| item `CommandExecution` | `exec_command` | `shell` | `cmd` (the `zsh -lc` string), `cwd` | `aggregated_output`, errors include a failed or declined status and a nonzero `meta.exit_code`, duration from `item.duration` |
| item `FileChange`, per changed path | `apply_patch` | `write` for `add`, else `edit` | `path`, `unified_diff` | stdout and stderr, error when failed or declined |
| item `ImageView` | `view_image` | `read` | `path` | one image, with [recorded previews](2026-12-12-codex-tool-results.md) in the app |
| item `Extension`, kind `web.search` | `web__run` | NULL | `action`, `query` | `results` text |
| raw call `collaboration.spawn_agent` | `spawn_agent` | `agent` | `task_name` | the child's final answer when the parent received one, else the call's output |
| raw call `collaboration.wait_agent` | `wait_agent` | NULL | `timeout_ms` | the call's output |

- **Never a call:** the `exec` script source, `wait`, `write_stdin` (no item of its own), the helpers `load`, `store`, `text`, `image`, and the items `SubAgentActivity` and `CollabAgentToolCall` (they link or repeat a raw call).
- **Any other raw call** is kept generically (name, arguments, output) with `op` from the shared name table, so `send_message` is `message`. Declared but never seen called: `request_user_input`, `request_user_input_async`, `send_message_to_user_async`, `followup_task`, `interrupt_agent`, `list_agents`, `clock.sleep`, `mcp__cua_repl.{js, js_reset}`.
- **No Codex rows:** `ask`, `workflow`, `swarm`. Shell reads stay `shell`: Codex's `parsed_cmd` is ignored, so `files` lists only `apply_patch` and `view_image` paths.

## 3. Lineage

- **Resume** appends to the same rollout; the session is re-read, with nothing copied.
- **Fork** (`session_meta.forked_from_id`, `thread_source` not `subagent`): `sessions.forked_from` is the parent's sid. The fork's rollout holds none of the parent's lines, so `copied` is 0 and `read` prints only the fork's own turns; `info` adds `forked   <parent sid> · earlier turns: ccm session read <parent sid>`.
- **Spawned agent** (`thread_source = subagent`, `parent_thread_id`): a child document of kind `subagent`, left out of `sessions` and `list`. Only lines at or after `subagent_history_start_ordinal` are read; the parent's history copied below it is ignored.
- **Child facts:** name = the last segment of `agent_path`; role = `agent_role`; `call_at` = the `spawn_agent` call, matched through the parent's `SubAgentActivity` item (`id` = call id, `agent_thread_id` = child); state `done` when its last turn completed, else `unfinished`.
- **Child's first turn** is a `user` turn reading `[task from /root · text encrypted on disk]`: Codex stores the task text encrypted in both rollouts.
- **Interrupt:** a Codex turn ending in `turn_aborted` sets `interrupted = 1` on its last turn; the killed command is a failed call with exit code -1.

## 4. `ccm sessions` SQL coverage

| View | Populated | NULL, 0 or no rows |
|---|---|---|
| `sessions` | `sid id provider project cwd branch title started ended turns prompts calls failed in_tok out_tok cache_write cache_read read_chars versions forked_from subagents child_calls child_failed child_in_tok child_out_tok` | `copied compactions abandoned workflows swarms` 0 |
| `turns` | `kind` (`user`, `assistant`), `text chars ts model effort version interrupted calls failed`, the four token columns | `skill source` NULL; `copy` 0; `effort` NULL where the turn recorded none |
| `prompts`, `replies` | all columns; `replies.duration_ms` from `task_complete.duration_ms` | `duration_ms` NULL for a turn with no `task_complete` |
| `calls`, `commands`, `failures` | `tool op summary input program programs path is_error signature result_* duration_ms meta` | `rejected` 0; `path` NULL on `exec_command` |
| `children` | one `subagent` row per spawned agent: `addr child kind call_at name role model state turns calls failed`, tokens, `duration_ms` | `workflow` empty |
| `events` | `turn_duration` with `{"durationMs": …}` | no other type |
| `questions workflows swarms board` | nothing | no Codex rows |

- **Title:** the last `thread_name` for the id in `session_index.jsonl`, else the first prompt's first line (`codex exec` sessions have no index entry).
- **Model, effort:** `turn_context.model`, `turn_context.effort`. **Version:** `session_meta.cli_version`. **Branch:** `session_meta.git.branch`, NULL outside a repository.
- **Tokens:** each response's `usage` summed once per assistant turn. `in_tok` = input minus cached input; `cache_read` = cached input; `out_tok` = output including reasoning; `cache_write` a measured 0. `thread_token_usage`, `turn_token_usage` and `event_msg.token_count` are never added (a fork's thread total starts from its parent's). On `01a24c05`: `in_tok` 100,876 + `cache_read` 1,115,648 = Codex's thread input 1,216,524; `out_tok` 6,748.
- **Saved reports** run unchanged; `hooks`, `compactions`, `questions`, `skills` return no Codex rows. **Store:** no table or column changes; its file is keyed by all three roots, and the two-root file it replaces is deleted on first open.

## 5. Expected output

Counts, ids and titles are from the real data; each `~N tok` is computed by the reader.

```
$ ccm sessions list --provider codex
19 sessions · 60 prompts · 1,123 calls, 90 failed
sid         provider  last active  prompts  calls  failed  read        title
01a24c10    codex     12-07 01:57        5     89       1  ~N tok      Inspect Rune app screenshots
01a24c7d    codex     12-07 01:53        2     22       4  ~N tok      Inspect Codex session storage
01a24c56-c  codex     12-06 22:42        1      0       0  ~N tok      Respond to greeting

$ ccm session info 01a24c05
session  01a24c05-d534-7320-9a90-502c272b95e4
kind     session
provider codex
title    Review fake-code removal
project  /Users/zillydev/my/Dev/Personal/claude-manager · main
span     2026-12-06 21:13 → 2026-12-06 21:15
turns    2 (1 prompts) · 38 tool calls, 9 failed
tools    exec_command 38
models   gpt-6.2-sol
sizes    read --detail prose ~N tok · calls ~N tok · results ~N tok · full ~N tok   (file 1.0 MB)

$ ccm session read 01a24c56-c189-7cd2-ac7a-9f93fa741897
── #1 user 01a24c57-76 · 12-06 22:42
hello

── #2 assistant 01a24c57-74 · 12-06 22:42
Hi! What can I help you with?

$ ccm --codex-root capture session tree 01a24d63
01a24d63 · session · Use the spawn_agent tool to start exactly one sub-agent. Give it this task: run the shell…
children 1 subagent

subagents
└─ #2.1  01a24d63/child  subagent · child · done · gpt-6.2-sol · 2 turns · 1 call

$ ccm --codex-root capture session read 01a24d63 --from 2
── #2 assistant 01a24d63-5 · 12-07 03:34 · 2 calls
▸1 spawn_agent: child → ~1 tok [→ 01a24d63/child · subagent]
▸2 wait_agent: timeout_ms: 10000 → ~12 tok
parent done
```

## 6. Fixtures

| Fixture | Source | Flow it proves |
|---|---|---|
| `commands` | real `01a24c05`, cut to about 15 lines | One `exec` producing three commands (one exit 2), a command completing after the script's output, one `wait`, a reasoning summary, two usage records, the title from the index. |
| `mixed` | the real session holding the one `FileChange`, about 15 lines | `apply_patch`, `view_image`, `web__run`, a prompt with an image, a turn with no effort, no Git metadata. |
| `resume` | captured `01a24d62-881b` | Two turns in one rollout with one header; no index entry, so the title falls back to the prompt. |
| `fork` | captured `01a24d62-e411`, with `resume` as its parent | `forked_from`, no copied turns, per-response tokens beside a thread total that includes the parent's. |
| `spawn` | captured `01a24d63-5351` and its child `01a24d63-694b` | The `children` row, the child address, `call_at`, the encrypted task, the report as the call's result, the copied prefix ignored, the child left out of `list`. |
| `interrupt` | captured `01a24d64-d5be` | `turn_aborted`, `interrupted = 1`, exit code -1, no reply duration. |

- **Sanitizing:** drop `base_instructions`, account and user ids, `world_state`, `additional_tools` and rate limits; rewrite home paths to `/Users/dev`; cut each `aggregated_output` to 200 characters. **Token guard:** in every fixture but `fork`, the last `thread_token_usage` equals the sum the reader stores.
- **Skill docs:** `SKILL.md` gains Codex in its description, the `<s>` and child-address lines and the "never read raw files" line; `across-sessions.md` gains the provider value and one Cross-CLI caveat line for what section 4 leaves empty.
- **Gates:** root `make test`, and `make test-client-live` because `crates/core/src/store/` changes.
