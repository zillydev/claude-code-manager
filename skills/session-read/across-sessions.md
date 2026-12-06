# Asking across sessions

`ccm sessions` queries an auto-synced store of all Claude Code, Antigravity CLI (`agy`) and Codex CLI sessions, excluding turns copied by forks or resumes so nothing is double-counted. `--root` / `--agy-root` / `--codex-root` (before `sessions`) override roots and omit every other CLI unless its env var (`CLAUDE_CONFIG_DIR` / `CCM_AGY_ROOT` / `CODEX_HOME`) is set.

## Scope

Every query shares these flags:

- `--project <text>`: cwd contains `<text>` (case-insensitive; repo name matches worktrees).
- `--since <when>` / `--until <when>`: age (`7d`, `36h`) or local date/datetime (`2026-11-23`, `2026-11-23T14:30`; bare `--until` is end-of-day).
- `--provider claude|agy|codex`, `--session <id>` (repeatable), `--copies` (include fork/resume duplicates).

Start with `ccm sessions list --project <text> --since 30d` (`--sort recent|size|failed|prompts`). Every header reports scope totals, a `children: N agents, M workflow runs` line (agents = subagents, teammates, workflow agents and swarm workers) and load failures — mention caveats that affect the answer. For load failures, run `ccm sessions cache --errors` or `ccm sessions cache --rebuild`.

## Pick by question

| Question | Command (`ccm sessions …`) |
|---|---|
| Counts, rankings, frequencies | `report` lists saved queries (`failures`, `silent`, `stops`, `repeats`, `questions`, `usage`, etc.). Run `report <name>` or print its SQL with `--sql`. Saved reports query top-level `turns`/`calls` only — pair `usage`, `activity`, `failures`, and `tools` with `children`/`workflows` SQL when sessions delegated work. |
| Custom count or breakdown | `schema` (<1,200 tok: views, columns, examples), then `sql "<SELECT …>"` (read-only; 10s limit — narrow scope or `LIMIT` when regexing call text). |
| Where X appeared / prior art | `find '<regex>'` — same filters as `ccm session find`, grouped by session (`--max N` default 2/session; `--count`; `--by project\|day`). |
| What sessions started (subagents, workflows, swarms) | `sql` over `children` (one row per agent; filter on `kind`), `workflows` (one per run), `swarms`, and `board` (one per post), plus `sessions` rollups (`child_calls`, `child_failed`, `child_in_tok`, `child_out_tok`, `swarms`) — run `schema` for column semantics. Child turns are not in `turns`/`calls`: open `addr` with `ccm session` or search a family with `ccm session find <s> '<regex>' --tree`. |
| User asks, corrections, decisions | `prompts` — oldest first, under the preceding reply tail (`--context N` default 300, `0` for none; `--full` avoids 600-char cap; `--after-interrupt`; `--grep '<regex>'`). |

Children examples:

```sql
select kind, model, count(*) n, sum(failed) failed, sum(out_tok) out_tok from children group by 1, 2 order by out_tok desc
select addr, name, status, agents, tokens, duration_ms / 60000 min from workflows where status != 'completed' order by tokens desc
```

Paste any `at` column or prompt header (`<sid> <turn>[.<k>]`) after `ccm session show` for the full turn/result (the store keeps prompts and prose whole, but only the head of tool results).

## Rules and caveats

- **Cross-CLI:** filter on `op` (`shell`, `read`, `edit`, `write`, `ask`, `agent`, `workflow`, `swarm`, `message`), not `tool` (`Bash` vs `run_command`). On Agy, `cache_write`/`version` are NULL (children too); `versions`/`abandoned`/`workflows` are `[]`/`0`/`0`, and its children are `subagent`/`swarm_worker` rows (`teammate`, `workflow_agent` and `workflows` rows are Claude Code only; `swarms`/`board` are Agy only); `events.type` is `turn_duration` or `compaction` (NULL `trigger`); `skill` is inferred from reading `…/skills/<name>/SKILL.md` until the next prompt (editing a skill counts too). On Codex, `skill`/`source` are NULL, `copied`/`compactions`/`abandoned`/`workflows`/`swarms` are 0, `cache_write` is a measured 0, `events.type` is `turn_duration` only, its only children are `subagent` rows, `questions`/`workflows`/`swarms`/`board` hold nothing, and shell reads stay `shell` (`files` lists only `apply_patch` and `view_image` paths).
- **Counts over intuition:** rank by printed counts. Failure `signature` normalizes numbers/paths on the last meaningful line — `show` one example before naming a cause. Piped failures (`cmd | tail`) can exit 0: check `report silent` or search `result_head regexp '…'` without `is_error`.
- **Budgets & cursors:** default 6K tokens (`-o <file>` writes all; `sql`/`report` text caps cells at `--width 120`, while `--json`/`--csv` write uncut rows to stdout and the scope header to stderr). `--after <cursor>` on `list`/`find`/`prompts` requires identical scope, sort, and filters.

## Reading across sessions (patterns, retros)

Read the cheapest view that can answer:

1. Pack into reader-sized files (creates `<dir>` and replaces prior chunks in it):
   ```bash
   ccm sessions pack --view prompts --since 14d --dir <scratch-dir> --target 50k --json
   ```
   Start with `--view prompts` (accepts `--full`, `--context`, `--grep`, `--after-interrupt`); escalate to `outline` or `read --detail calls` only if needed.
2. Tell the user the view, chunk count, and tokens before dispatching. Past 8 chunks, narrow scope or raise `--target`; never drop chunks silently.
3. Give each chunk to one reader (subagent on a lighter model, or a workflow): read whole and write JSONL with `addr` (`<sid> #n` or `<sid> <turn id>`), `quote` (exact user words), and question fields.
4. Verify every reader file before merging: `ccm sessions check <file> --fix` (an `addr` may name a child, `<sid>/<child> #n` or `<sid>/board <seq>`; `ok` matches; `moved` fixes in place; `ambiguous`/`missing` gain a `check` field — drop or inspect with `ccm session show`).
5. Merge surviving lines. Sessions are independent: nothing supersedes another, and repeated findings are counts. Report session counts and projects from checked lines or `sql`, citing addresses.

For a **retro**, also run `report stops`, `report repeats`, `report questions`, and `report failures` over the scope, plus `sql` over `children` (`failed > 0`) and `workflows` (`status != 'completed'`) since saved reports cover top-level turns/calls only. Propose the lowest preventing mechanism: check/lint/test → hook → script/CLI change → skill/note → instruction prose last. Read existing rules, hooks, skills, and checks first — a broken existing rule means the mechanism is too weak, not missing. Report proposals with evidence and edit no harness files yourself.
