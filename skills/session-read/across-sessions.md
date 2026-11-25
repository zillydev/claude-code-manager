# Asking across sessions

`ccm sessions` answers from a store of every Claude Code and Antigravity CLI (`agy`) session's turns, tool calls and harness events. Each command first re-reads the sessions whose files changed, so the answer is current, and leaves out the turns a fork or resume copied from another session, so nothing is counted twice. `--root` and `--agy-root` (before `sessions`) read other roots; naming one leaves the other CLI's sessions out.

## Scope first

Every command takes the same flags, and they narrow everything it reads:

- `--project <text>`: sessions started in a directory whose path contains the text. A repo's name also matches its worktrees.
- `--since <when>` / `--until <when>`: an age (`7d`, `36h`) or a local date (`2026-11-23`, `2026-11-23T14:30`).
- `--provider claude` or `--provider agy`: the sessions one CLI recorded.
- `--session <id>`: one session; may repeat.
- `--copies`: count copied turns too. Leave it off unless the question is about a fork itself.

The first lines of every answer say what the scope holds and what was not read (subagent transcripts, workflow runs, sessions that failed to load). Say so when it bears on the answer: a count of tool calls does not include what subagents ran.

```bash
ccm sessions list --project <text> --since 30d     # the sessions in scope: last active, prompts, calls, failures, size
```

## Then pick by the kind of question

| The question | Run |
|---|---|
| How many, how often, which most (anything you would count) | `ccm sessions report` lists the saved queries: `failures`, `silent`, `stops`, `repeats`, `questions`, `skills`, `tools`, `rereads`, `compactions`, `usage`, `hooks`, `activity`. Run one with `ccm sessions report <name>`. |
| A count no report gives | `ccm sessions schema` (under 900 tokens: the views, their columns, worked queries), then `ccm sessions sql "<select …>"`. `report <name> --sql` prints a query to adapt. |
| Where something was mentioned, or how it was done before | `ccm sessions find '<regex>'`: the same search as `ccm session find`, over every session in scope, hits grouped by session. `--op shell` keeps the shell commands of both CLIs. `--count` for one line per session, `--by project` or `--by day` for totals. |
| What the user asked for, corrected or decided | `ccm sessions prompts`: everything typed, oldest session first, each prompt under the end of the reply it answers. `--after-interrupt` keeps the ones typed after stopping the agent; `--grep '<regex>'` narrows by the prompt's text. |

A row's `at` column and the first words of a prompt entry are an address: paste it after `ccm session show` to read that turn or call whole (`ccm session show 59a0dc6a 654b9adc.1`). The store keeps prompts and prose whole but only the head of a tool result, so fetch the body there before you quote it.

The two CLIs share every view and column. `tool` is each CLI's own name for a tool (`Bash`, `run_command`), so filter on `op` (`shell`, `read`, `edit`, `write`, `ask`, `agent`), which is the same for both. What Antigravity does not record is NULL or empty:

| Column | Antigravity CLI |
|---|---|
| `cache_write`, `version` | NULL |
| `versions`, `abandoned`, `workflows` | `[]`, 0, 0 |
| `events.type` | `turn_duration` and `compaction` only, with a NULL `trigger` |
| `skill` | the skill whose `…/skills/<name>/SKILL.md` the reply read, until the next prompt: a reading of intent, so a `SKILL.md` opened only to look at it counts too |

Rank by the counts the commands print, never by your own impression of how often something happened. A `signature` groups failures by their last meaningful line with numbers and paths blanked; it is a grouping key, so open one example before you name a cause. A call counts as failed by the exit status of the last command in its pipeline, so `x | tail` hides x's failure: `report silent` lists the commands that reported success but printed a shell error, and for anything else search the result text (`result_head regexp '…'`) without filtering on `is_error`.

Output stops at a token budget (default 6K). `list`, `find` and `prompts` end with the command that continues (`--after <cursor>`); `sql` and `report` say how many rows were cut, and the way on is a narrower query or `-o <file>`. `--json` and `--csv` on `sql` and `report` print uncut cells.

## A question that needs reading, not counting

"What do my corrections have in common", "why does this keep failing", a retro of a project or period: no query names the pattern, so the sessions have to be read. Reading everything is out of reach (the conversations are over 100M tokens), so read the cheapest view that can answer.

1. Pack the view into reader-sized files. It prints the size before anything reads it:
   ```bash
   ccm sessions pack --view prompts --since 14d --dir <empty scratch dir> --target 50k --json
   ```
   `prompts` is what the user typed with the end of each reply (14 days is about 120K tokens). `outline` adds each reply's tools, size and closing text; `read --detail calls` is the conversation itself and is many times larger. Start with `prompts`.
2. Tell the user the view, the chunk count and the tokens before starting. Past eight chunks, narrow the scope or raise `--target`; never drop a chunk silently.
3. Give each chunk file to one reader (a subagent on a lighter model). Tell it to Read its file from start to end and write its findings to a file as JSON lines, each with `addr` (the address above the user's words, as `<sid> #n` or `<sid> <turn id>`) and `quote` (the user's exact words), plus whatever fields the question needs.
4. Check every reader's file before you use it. Readers misplace quotes:
   ```bash
   ccm sessions check <file> --fix
   ```
   `ok` is at its address. `moved` was on one nearby turn, and `--fix` corrects the address. `ambiguous` and `missing` lines get a `check` field: drop them, or look at the turn with `ccm session show` first.
5. Merge what survives. The sessions are independent conversations: nothing in one supersedes another, and the same finding in several sessions is a count, not a repeat. Say how many sessions and which projects each point rests on, taking those counts from the checked lines or from `sql`, and cite addresses.

For a retro, also run the `stops`, `repeats`, `questions` and `failures` reports over the same scope and merge their rows in. For each pattern, propose the lowest mechanism that would have prevented it: a check, lint or test first; then a hook; then a script or CLI change; then a skill or note; a sentence in an instruction file last. Before proposing one, read the instruction files, skills, hooks and checks that already apply: a rule that exists and was broken anyway means the mechanism is too weak, which is a different finding from a missing rule. Write the report with the evidence under each proposal, and change no harness file yourself.

## Errors

- **`--session …: no session id starts with it`**: check the id with `ccm sessions list`.
- **`only SELECT is allowed here`**: `sql` reads; it cannot write, attach a file or change a setting.
- **`the query ran for 10 s and was stopped`**: narrow the scope or add a `limit`; a regex over every call's text is the usual cause.
- **`--after …: no such entry in this listing`**: the scope, sort and filters must be the ones of the page the cursor came from.
- **`failed to load: N sessions`** in a header: `ccm sessions cache --errors` lists them with the reason. `ccm sessions cache --rebuild` rebuilds the store from the transcripts; nothing is lost by deleting it.
