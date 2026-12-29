# Asking across sessions

`ccm sessions` queries an auto-synced store of all Claude Code, Antigravity CLI (`agy`), Codex CLI and OpenCode sessions, excluding turns copied by forks or resumes so nothing is double-counted. `--root` / `--agy-root` / `--codex-root` / `--opencode-root` (before `sessions`) override roots and omit every other CLI unless its env var (`CLAUDE_CONFIG_DIR` / `CCM_AGY_ROOT` or `CCM_AGY_HOME` / `CODEX_HOME` / `OPENCODE_DB` or `CCM_OPENCODE_HOME`) is set.

## Scope

Discovery, reports, SQL and packing share these scope flags.

- Combine `--repo <repo>`, `--workspace <ref>`, `--kind <kind>` and `--space <space>`. Active and archived workspaces match using current links and labels, including sessions started under a former path. A repo name covers every space unless narrowed. Only `--repo` also finds sessions outside workspaces, by whole folder component matching a repo name or alias without regard to case.
- Check `ccm workspace ls <text>` or `ccm workspace ls --repo <repo>` for existing work. Use `ccm workspace get <ref>` for the folder and running session IDs. A linked repo describes workspace scope. To see actual edits use `ccm session files <id>`.
- SQL views expose `workspace`, `repos` (comma-separated), `kind` (workspace type) and `space`. Outside workspaces, `workspace` is the folder name. Use `turn_kind` for turns and prompts, `child_kind` for children and `post_kind` for board posts.
- `--since <when>` / `--until <when>`: age (`7d`, `36h`) or local date/datetime (`2026-11-23`, `2026-11-23T14:30`; bare `--until` is end-of-day).
- `--provider claude|agy|codex|opencode`, `--session <id>` (repeatable), `--copies` (include fork/resume duplicates).
- Sessions an agent started with `ccm session spawn` (spawned workers) are folded into the session at the top of their chain of spawns: they are rows of its `children` (`child_kind = 'spawned_worker'`), counted in its `workers` and included in its `child_*` rollups, and left out of every other view. `--workers` puts them in the top-level views too, for questions about the workers themselves. A worker named by `--session` or `--session-file` is always included. With `--workers`, never add `child_calls` to `calls`: each worker is already in both.
- `--session-file <file>` adds full IDs from `list --ids` or `find --ids`, one per line. `--exclude-session <id>` drops a session by prefix. Exclude the current session when a search might pick up your own investigation.

Start with `ccm sessions list --repo <repo> --since 30d --budget 1500` (`--sort recent|size|failed|prompts`). Every header reports scope totals, a `children: N agents, M workflow runs` line (agents = subagents, teammates, workflow agents and swarm workers; spawned workers are counted apart), how many spawned workers the top-level views skip, and load failures — mention caveats that affect the answer. For load failures, run `ccm sessions cache --errors` or `ccm sessions cache --rebuild`.

## Pick by question

| Question | Command (`ccm sessions …`) |
|---|---|
| Retrospective | `retro --since 14d --budget 1500` gives counts, examples and a follow-up command for each section. `--limit` sets rows per section. |
| Counts and rankings | `report` lists saved queries. Use `report <name> --sql` for the SQL. `report delegation` covers agents. `report failures --tree` separates parent and child failures. Other call and turn reports cover parents. |
| Shell failures and timing | `report commands --program git --by provider` groups primary programs such as git status and git diff. Check exits, timed and compound counts before interpreting percentiles. Times measure the entire shell call. |
| Custom breakdown | `schema commands replies` lists just those views. `schema` gives all views and examples. Use `sql "<SELECT …>"` for read-only queries with a 10-second limit. |
| Recover a conversation | `find '<regex>' --conversation --context 1 --sort recent --budget 1500` searches prose and ranks user hits first. Add `--role user` to match only prompts. Ordinary `find` also searches calls and results. `--max N` controls hit lines per document, `--count` hides hits and `--by workspace\|day` groups totals. |
| Compare sessions | Save `find '<regex>' --conversation --ids -o <selection>`, then use `compare --session-file <selection> --jsonl`. Reuse the file with reports, SQL, prompts or pack. Selections identify parents even for child matches. |
| What sessions started (subagents, spawned workers, workflows, swarms) | `sql` over `children` (one row per agent; filter on `child_kind`), `workflows` (one per run), `swarms`, and `board` (one per post), plus `sessions` rollups (`child_calls`, `child_failed`, `child_in_tok`, `child_out_tok`, `swarms`, `workers`) — run `schema` for column semantics. Use `find '<regex>' --tree` for child turns. Both tree commands read whole owned children of the selected parents, including child turns outside the parent time window, and the spawned workers they own. A spawned worker's hits carry its own ID, so open them with `ccm session show <worker> <turn>`, while `--ids` prints the owner's. |
| User asks, corrections, decisions | `prompts` — oldest first, under the preceding reply tail (`--context N` default 300, `0` for none; `--full` avoids 600-char cap; `--after-interrupt`; `--grep '<regex>'`). |

Use these queries to check delegated work and timing coverage.

```sql
select provider, count(*) calls, count(duration_ms) timed, percentile(duration_ms,95) p95_ms from commands group by provider
select child_kind, model, count(*) n, sum(failed) failed, sum(out_tok) out_tok from children group by 1, 2 order by out_tok desc
select sid, spawned_by, provider, calls, failed, out_tok from sessions where spawn_root = '<sid>' order by out_tok desc -- needs --workers
select addr, name, status, agents, tokens, duration_ms / 60000 min from workflows where status != 'completed' order by tokens desc
```

Open any `at` with `ccm session show <sid> <turn>[.<k>]`. For several, use `ccm sessions show '<sid> <turn>' '<sid> <turn>.<k>' --jsonl`. The store caps each input string at 500 characters. Check `input_chars > length(command)` for clipped shell commands. Results retain 300 leading characters on success or the first 1,200 and last 600 on failure.

## Rules and caveats

- **Cross-CLI:** filter on `op` (`shell`, `read`, `edit`, `write`, `ask`, `agent`, `workflow`, `swarm`, `message`), not `tool` (`Bash` vs `run_command`). On Agy, `cache_write`/`version` are NULL (children too); `versions`/`abandoned`/`workflows` are `[]`/`0`/`0`, and the children it records itself are `subagent`/`swarm_worker` rows (`teammate`, `workflow_agent` and `workflows` rows are Claude Code only; `swarms`/`board` are Agy only); `events.type` is `turn_duration` or `compaction` (NULL `trigger`); `skill` is inferred from reading `…/skills/<name>/SKILL.md` until the next prompt (editing a skill counts too). On Codex, `skill`/`source` are NULL, `copied`/`compactions`/`abandoned`/`workflows`/`swarms` are 0, `cache_write` is a measured 0, `events.type` is `turn_duration` only, the only children it records itself are `subagent` rows, `questions`/`workflows`/`swarms`/`board` hold nothing, and shell reads stay `shell` (`files` lists only `apply_patch` and `view_image` paths).
- **Counts over intuition:** rank by printed counts. Failure `signature` normalizes numbers/paths on the last meaningful line — `show` one example before naming a cause. Piped failures (`cmd | tail`) can exit 0: check `report silent` or search `result_head regexp '…'` without `is_error`.
- **Exit status** — `tool_failed` records the tool error flag. `exit_code` is NULL when unknown. `is_error` includes explicit nonzero exits even when the tool ran successfully. The `failures` view excludes rejections. Inspect an example before treating a nonzero exit as a problem.
- **Output size** — Start with `--budget 1500` for each text query and run one at a time. The CLI defaults to 6K. Keep scope, sort and filters unchanged when following `--after` on list, find or prompts. A text page always keeps its first entry. Use `-o <file>` without a budget or limit for the complete listing.
- **Structured output** — Use `--limit N` with `--jsonl` for bounded records. SQL, report and compare also support `--json` and `--csv`. Machine output bypasses text budgets and cell widths, with scope information on stderr. Give repeated SQL columns distinct `AS` aliases. Prefer SQL aggregation to dumping raw rows.

## Reading across sessions (patterns, retros)

Read the cheapest view that can answer:

1. Pack into reader-sized files (creates `<dir>` and replaces prior chunks in it):
   ```bash
   ccm sessions pack --view prompts --since 14d --dir <scratch-dir> --target 50k --json
   ```
   Start with `--view prompts` (accepts `--full`, `--context`, `--grep`, `--after-interrupt`); escalate to `outline` or `read --detail calls` only if needed.
2. Tell the user the view, chunk count, and tokens before dispatching. Past 8 chunks, narrow scope or raise `--target`; never drop chunks silently.
3. Give each chunk to one reader (subagent on a lighter model, or a workflow): read whole and write JSONL with `addr` (`<sid> #n` or `<sid> <turn id>`), `quote` (exact user words), and question fields.
4. Verify the reader files together with `ccm sessions check --dir <reader-files> --json --verified <new-file>`. Use a separate directory containing only reader JSONL files, and put the new file outside it. The export includes exact matches and unique corrections, including child and board addresses. Review ambiguous, missing or invalid lines with `check <file>`. Only `--fix` edits the inputs.
5. Merge surviving lines. Sessions are independent: nothing supersedes another, and repeated findings are counts. Report session counts and workspaces from checked lines or `sql`, citing addresses.

For a **retro**, start with `retro`, follow up on the sections affecting the answer and inspect `report failures --tree` and unfinished workflows when there is delegated work. Prefer a check, lint or test, then a hook, script, CLI improvement, skill or note, with instruction prose last. Read existing rules, hooks, skills, and checks first — a broken existing rule means the mechanism is too weak, not missing. Report proposals with evidence and edit no harness files yourself.
