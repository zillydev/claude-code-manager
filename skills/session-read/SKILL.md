---
name: session-read
description: Use when asked about a Claude Code, Antigravity CLI (`agy`), Codex CLI or OpenCode session (by id, message-id range, or recent workspace activity), before reading `~/.claude/projects/**/*.jsonl`, `~/.gemini/antigravity-cli/conversations/*.db`, `~/.codex/sessions/**/rollout-*.jsonl` or `~/.local/share/opencode/opencode.db` by hand, or for cross-session questions (patterns, recurring failures, corrections, retros). Inspects transcripts read-only via `ccm session` and `ccm sessions` (for live workers you spawned, use `session-run`).
---

# Reading sessions

- **Many sessions** (patterns, recurring failures, corrections, retros, "how we did X before"): read `across-sessions.md` beside this file and use `ccm sessions`. Never loop `ccm session` — fork/resume copies make up ~1/3 of transcript lines and double-count.
- **One session, no id yet** ("my last session on this repo"): find `<s>` with `ccm sessions list --repo <name> --since 7d --budget 1500`. It leaves out sessions the user archived and says how many: add `--all` to have them.
- **Live workers you spawned:** use `session-run` (`ccm session wait|watch|ls`) rather than polling transcripts on disk.

Never read, grep, or jq raw session or child files (`subagents/`, `workflows/`, `swarm/`). Claude Code `.jsonl` files are mostly base64 images, thinking signatures, and duplicated tool output. Antigravity CLI splits each session across `brain/<id>/.system_generated/logs/transcript[_full].jsonl` (step text) and `conversations/<id>.db` (Esc-canceled steps, backgrounded command final statuses, call/result pairing), so neither raw file is complete. A Codex rollout repeats every message, script output and running token total beside the items that are the conversation, and its SQLite databases repeat them again, so raw counts come out double.

## Target and addresses

Use `ccm`; if it is missing, tell the user to run `cargo install --git https://github.com/zillydev/claude-code-manager --locked claude-code-manager-cli` and stop.

- **`<s>`:** session id (including OpenCode `ses_…`), unique 4+ char prefix (8 is typical; Codex ids made within a minute share 8, so use what `list` prints, e.g. `01a24cfb-c`), or file path (`.jsonl`, `conversations/<id>.db`, `transcript[_full].jsonl`, a Codex `rollout-<time>-<id>.jsonl`, or `<opencode.db>/<ses_…>`). Searches `~/.claude`, Agy's store (`$CCM_AGY_ROOT`, else `$CCM_AGY_HOME/.gemini/antigravity-cli`, else `~/.gemini/antigravity-cli`), `$CODEX_HOME` or `~/.codex`, and `$OPENCODE_DB` or `$XDG_DATA_HOME/opencode/opencode.db`; `--root` / `--agy-root` / `--codex-root` / `--opencode-root` (before `session`) override them and omit every other CLI unless its env var (`CLAUDE_CONFIG_DIR` / `CCM_AGY_ROOT` or `CCM_AGY_HOME` / `CODEX_HOME` / `OPENCODE_DB` or `CCM_OPENCODE_HOME`) is set.
- **Child `<s>`:** `<session>/<child>` opens what a session started (copy addresses from `tree <s>` or `[→ <addr>]`): a workflow run (`da50b299/wf_c9ba42b7`), a subagent or workflow agent (`da50b299/a6563289`), a teammate or swarm worker by name (`4493c77f/companion-latest-main`, `0a572bd7/stage2-integrator`), an Agy child uuid prefix, a Codex agent by its task name (`01a24d63/child`, one it spawned `01a24d63/child/grand`; two one agent spawned under one name get `child~<id prefix>`), or the swarm board (`0a572bd7/board`). Bare child id prefixes (`wf_c9ba42b7`, `a6563289`, `bc96853b`, a Codex agent's `01a24d63-69`) and direct child file paths (`agent-<id>.jsonl`, `wf_<id>.json`, `board.jsonl`, child `.db`, an agent's rollout) also work when no top-level session id shares the prefix; names and `board` require `<session>/`.
- **Kinds:** `info` prints the document's `kind` (`session`, `subagent`, `teammate`, `workflow_agent`, `swarm_worker`, `workflow`, `swarm_board`) with its parent and spawning call. Children add turn kinds: `phase` (a workflow phase, its agents as `workflow_agent` calls) and `brief`/`post` (a board message).
- **Turn:** printed `#n <kind> <8-char-id>` (`-` if uuid-less). Address by `n` (digits only — **no `#`**) or any unique 4+ hex prefix of a message id. Cite a turn by its id in anything kept; `#n` is a position in the current rendering. A reply is one turn however many messages and tool calls it holds; a stop is its own `interrupt` turn.
- **Call:** `<turn>.<k>`, 1-based (`13.4`, `8fa93966.4`).
- **Range:** `--from <addr> --to <addr>` (inclusive; either end optional; accepts `<turn>` or `<turn>.<k>`). Works on `prompts`, `outline`, `read`, `find`, `chunks`, `files`, and `commands`. Pass both when the user gives two message ids.
- **Fork:** `ccm session fork <s> --at <turn>` (kept) or `--before <turn>` (dropped) takes the same turn addresses, never a call's, and starts a new session from there (see `session-run`).

## Reading one session

Start with `ccm session info <s>` (~300 tok). Its `provider` line names the CLI, its `models` line each model with the reasoning efforts it ran at (most used first; `efforts` in `--json`), its `children` line flags delegated work, and its `next` line sizes `<s>` itself:

- **When `info` prints `children` and the question touches delegated work** (what was investigated, edited, run, or coordinated), do not stop at the parent transcript even if it fits: run `tree <s>` to locate children, open `<sid>/board` first for a swarm or `<sid>/wf_…` for a workflow, follow `[→ <addr>]` on spawning calls, or pass `--tree` to `find`/`files`/`commands`.

1. **Fits (`<= 6K` tok, or `<= 40K` tok via file):** `ccm session read <s>`, or `ccm session read <s> -o <scratch-file>` and inspect with your file-reading tool. Put `-o` files in a scratch/temp dir (create parent dirs first; `-o` does not `mkdir -p`), never in the repo working tree.
2. **Too large, targeted question:** locate, then fetch.

| Command (`ccm session …`) | Gives you |
|---|---|
| `prompts <s> [--full]` | User turns, slash/`!` commands, and question answers (`answer`). Truncated at 600 chars unless `--full`. |
| `outline <s> [--preview N]` | One entry per prompt/reply (tools, failures, size, closing text), `task` turns, and segments. |
| `find <s> '<regex>' [--tree]` | Rust regex (`-s` case-sensitive, `-F` literal, `--max N` default 40); one line per matching block (`×N` = N matches; snippet and result `L<n>` are match 1 only). |
| `read <s> [--from <a>] [--to <b>]` | Conversation text (`--detail prose\|calls\|results\|full`, default `calls`, `--cap N`). Keep `calls` and `show` specifics. |
| `read <s> --tail [N] [-o <file>]` | Both `read <s> --tail` and `read --tail <s>` print only the latest reply's prose. A positive N selects the last N turns with normal detail and budget options. Omit `--from` and `--to`. |
| `show <s> <turn>[.<k>]` | Whole turn or one call's input + result; on a workflow run, `show <wf> script\|args\|logs\|result\|error` prints one section. On `<turn>.<k>` and sections only: `--lines a-b` (or `a-`), `--grep '<regex>' -C 2`. |
| `tree <s> [--json] [-o <file>]` | What it started: workflow runs, its swarm (board, workers), teammates and subagents, each with its spawning `#n.k`, address and the stats the `children` view holds (model, state, turns = prompts + replies, calls, failed); for a workflow run, its phases and agents. |
| `files <s> [--tree]` | Files touched by file tools only (shell edits like `sed`/`cp`/`git` are omitted). |
| `commands <s> [--failed] [--tree]` | Shell commands in order. `--failed` checks exit status only (`cmd \| tail` can hide as `ok`; search results with `find`). |

`find` filters: `--in prose,calls,results`, `--role user|assistant`, `--op shell|read|edit|write|ask|agent|workflow|swarm|message` (`agent` includes a workflow run's `workflow_agent` calls), `--tool <name>` (`--op`/`--tool` drop prose).

`--tree` on `find`, `files` and `commands` also reads every document `<s>` started, and theirs (subagents, teammates, workflow runs and their agents, swarm workers and board; not what a fork inherited), tagging each line `[<addr> <kind> #<turn>.<k>]`; `--from`/`--to` cut only `<s>` itself.

**Evidence rule:** user turns (`prompts`, `find --role user`) prove user intent/decisions. Assistant prose — including subagent `task` reports, `board` posts, and workflow summaries — is a claim; tool output (follow `[→ <addr>]` when needed) or the user's reply is the fact.

3. **Too large, whole-span question** (summary, handoff, "what went wrong"): use the workflow below.

## Output and coverage

- **Budgets:** default 6K tokens (`--budget 20k` or `-o <file>` for uncut; `info`/`chunks` unbudgeted; sizes = `chars / 4`). `read`, `prompts`, `outline`, and `show <turn>.<k>` print an exact continuation command; `find`, `files`, and `commands` ask you to narrow `--from/--to` (with `--tree`, to one document's address) or use `-o`; `tree` asks for a child's address or `-o`.
- **`recap` turns:** compaction summaries (Claude Code compaction or Agy checkpoint). `read` collapses them to one line and `find` skips them; `show <s> <turn>` prints one whole.
- **Children & board wakeups:** child documents are separate from the parent; `info` counts them on `children` and `tree <s>` lists them. In `read`/`show`, spawning calls end with `[→ <addr> · …]` (and workflow agent calls with `[→ <addr>]` for the agent's transcript). On a workflow run, `read <wf>` prints header sections, phases/agents, and the result head; `show <wf> 1.1` prints one agent's full prompt + result. In an Agy coordinator's `outline` and `read`, board-wakeup runs fold into `#15–#40 board · 9 wakeups (seq #10–#18) · ccm session read <s>/board --from 10 --to 18` (`--detail full` and `show` print the literal turns).
- **Background reports** land in a later `task` turn (`outline` or `find --tool task`, then `show <s> <turn>.1`). Rewound branches stay unread (`info` counts them).

## Whole-span workflow

1. Plan: `ccm session chunks <s> [--from <a> --to <b>] --target 50k --json`
2. `mkdir -p <dir>` (empty scratch dir) and tell the user in one line the chunk count and models/tiers you are starting.
3. Run the bundled script for your harness:
   - **Claude Code (`Workflow`):** `scriptPath` = `<skill-dir>/session-digest.js`, `args`: `{"plan": <chunks JSON>, "question": "<question>", "dir": "<dir>"}` (optional: `bin` if `ccm` is absent; `readModel`/`readEffort`/`answerModel`/`answerEffort` only if asked — defaults `sonnet`/`medium` → `opus`/`high`).
   - **Antigravity CLI (`run_workflow`):** `ScriptPath` = `<skill-dir>/session-digest.py`, `Args`: `{"plan": <chunks JSON>, "question": "<question>", "dir": "<dir>"}` (optional: `bin`, `read_model` default `"flash"`, `answer_model` default `"pro"`).
   - **No workflow tool:** one subagent per chunk (`read --from <from> --to <to> -o <dir>/chunk-<i>.txt`, read whole, return cited evidence), then merge.
4. Read `<dir>/answer.md` with your file-reading tool (ignore truncated workflow return output). Spot-check key claims at their cited addresses with `show` or `read`, then answer citing turns.
