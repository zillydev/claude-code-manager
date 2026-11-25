---
name: session-read
description: Use when the user gives a Claude Code or Antigravity CLI (`agy`) session id, or two message ids in a session, and asks anything about that conversation — what happened, what was decided and why, what was run, what failed, where a fact came from, or for a summary of it or of a range. Also use whenever you are about to grep, jq or python a `~/.claude/projects/**/*.jsonl` transcript, or open a `~/.gemini/antigravity-cli/conversations/*.db`, by hand. Also use when the question is what the user's sessions show across conversations: a pattern across all of them, everything in one project, what keeps failing, what the user keeps correcting, how something was done before, or a retro of a project or period. Read-only; it reads through the `ccm session` and `ccm sessions` commands and, for a span too large for one context, a chunked workflow.
---

# Reading a session

A session file is mostly not conversation (base64 images, thinking signatures, duplicated tool output, reminders), and one line of it can be megabytes. Never open, grep or jq the `.jsonl`. Read it through `ccm session`, which prints the conversation as the app shows it, in pieces you choose, each with an id you can ask for again.

An Antigravity CLI session is read the same way. It is a SQLite database (`~/.gemini/antigravity-cli/conversations/<id>.db`) with a JSONL export under `brain/<id>/`; neither holds the conversation whole, so never query the one or grep the other. `info` names which tool a session belongs to on its `provider` line.

## The binary

The commands below call `ccm`. If the shell says it is not found, use `claude-code-manager` in its place (the same binary under its long name); if that is missing too, tell the user to run `cargo install --path crates/cli` in a claude-code-manager checkout and stop.

`<s>` below is a session id, a unique prefix of one (8 characters is normally enough), or the path of its file: a Claude Code `.jsonl`, or an Antigravity CLI `conversations/<id>.db` or its `transcript_full.jsonl`. Ids are looked up under both `~/.claude` and `~/.gemini/antigravity-cli`. `--root <dir>` and `--agy-root <dir>` (before `session`) read other roots; naming one leaves the other tool's sessions out.

## Addresses

- A **turn** is printed as `#n` with an 8-character id: `#13 assistant 8fa93966`. Name it by either: `13` or `8fa93966`. Any message id the user copied from the app works too, in full or as a prefix. Antigravity CLI numbers its steps instead of naming them, so the ids of its turns are ones `ccm` and the app derive: use them as printed.
- A **tool call** is `<turn>.<k>`, the k-th call in that turn: `8fa93966.4` or `13.4`.
- A **range** is `--from <addr> --to <addr>`, inclusive. Either end can be left out. `prompts`, `outline`, `read`, `find`, `chunks`, `files` and `commands` all take one. When the user gives two message ids, those are the range: pass them to every command.

## How to read

For one session, always start with `info`. It costs about 300 tokens, and its `next` line tells you which of the first three cases below you are in. A question about many sessions is the fourth.

```bash
ccm session info <s>
```

**1. It fits.** Read it.

```bash
ccm session read <s>                      # prints up to ~6K tokens, then the command that continues
ccm session read <s> -o <file>            # larger: writes it all, then Read the file
```

**2. It is too large, and the question is about one thing** (a decision, an error, a file, a command). Locate, then fetch. Do not read the whole session for this.

| You want | Run |
|---|---|
| What the user asked for, in order | `prompts <s>` — also lists their answers to the assistant's questions, marked `answer` |
| The shape of the session: each prompt, and each reply's tools, size and closing text | `outline <s>` |
| Where something is mentioned | `find <s> '<regex>'` — a Rust regex, case-insensitive unless `-s`; `-F` matches literally. Add `--in prose`, `--in calls` or `--in results`, `--op shell` (also `read`, `edit`, `write`, `ask`, `agent`: what a call does, whichever CLI's tool made it), `--tool <name>` (a tool's own name, such as `Bash` or Antigravity's `run_command`), `--role user` to narrow. One line per piece of text that matched; `×N` means N matches in it, and `L<n>` on a result hit is the line to pass to `show --lines` |
| The conversation around a hit | `read <s> --from <addr> --to <addr>` — a few turns at a time: one reply can hold dozens of calls and use the whole budget, and `outline` shows each reply's size before you read it |
| One tool call's whole input and output | `show <s> <turn>.<k>` — for a long result add `--grep '<regex>' -C 2` or `--lines a-b` |
| Which files were read, edited, written | `files <s>` |
| What was run in the shell, and what failed | `commands <s>` / `commands <s> --failed` |

For what the user wanted, decided or confirmed, the evidence is in user turns (`prompts`, `find --role user`). An assistant saying something is verified or done is its claim; the tool output it rests on, or the user's reply, is the fact.

`read --detail` sets how much of each tool call you see: `prose` (none), `calls` (one line each, the default), `results` (capped inputs and outputs), `full`. Start at `calls`, and `show` the calls that matter instead of raising the detail for everything.

**3. It is too large, and the question needs all of it** (a summary, "what went wrong", "what did we decide", a handoff). Use the workflow below.

**4. The question spans many sessions** (what keeps failing, what the user keeps asking for or correcting, how something was handled before, everything in one project or one week), of either CLI. Do not loop the commands above over session files: a third of what the files hold is history a fork or resume copied from another session, so a loop counts things twice. Read `across-sessions.md`, beside this file, and use `ccm sessions`.

## Rules of the output

- Every command stops at a token budget (default 6K) and ends with the exact command that continues. Follow it, or pass `-o <file>` to write everything and Read the file. Raise it with `--budget 20k` only when you will use the text.
- Anything cut says how much and how to get it: `…[+2.1K tok · ccm session show <s> 8fa93966.4]`.
- Sizes are estimates (characters ÷ 4).
- A `recap` turn is the summary a compaction (an Antigravity CLI checkpoint) wrote. It repeats earlier turns, so `read` prints it as one line and `find` skips it; `show` it when you want the session's own summary of what came before.
- Not read: subagent transcripts, workflow runs and rewound branches. `info` says how many there are. A subagent's brief is its `Agent` call (`invoke_subagent` in an Antigravity CLI session). For background work (an `Agent` or `Workflow` call whose result is only a launch receipt) the report is not that result: it is a later `task` turn, whose one call holds it (`show <s> <task turn>.1`).

## A span that does not fit: the workflow

`session-digest.js`, beside this file, reads the span in chunks with one reader each and merges their notes. Workflow scripts cannot run commands, so you make the plan and pass it in.

1. Plan the chunks, for the whole session or the user's range:
   ```bash
   ccm session chunks <s> [--from <addr> --to <addr>] --target 50k --json
   ```
2. Tell the user in one line what you are starting: how many chunks, readers on Sonnet at medium effort, the merge on Opus at high effort.
3. Call the Workflow tool with `scriptPath` set to the absolute path of `session-digest.js` in this skill's directory, and `args`:
   ```json
   {
     "plan": <the JSON that chunks printed, as an object>,
     "question": "<the user's question, with what they need it for>",
     "bin": "<what `command -v ccm` prints>",
     "dir": "<an empty scratch directory>"
   }
   ```
   Leave `question` empty for a general digest of the span. The models and efforts are fixed in the script, whatever this session runs at; pass `readModel`, `readEffort`, `answerModel` or `answerEffort` only when the user asks for different ones.
4. It returns `{file, summary, gaps, missing}`. Read `file` (`<dir>/answer.md`) with the Read tool: it holds the full answer, the evidence with addresses, and the gaps. Do not parse the workflow's output file. Before you rely on a claim, check it at the address it cites with `show` or `read`: the readers can be wrong. Then answer the user, citing turns.

If the Workflow tool is not available, do the same by hand: one subagent per chunk, each told to run `read --from <from> --to <to> -o <file>`, Read the file, and return evidence with addresses; then merge.

## Errors

- **`no message id matches '…'`**: the id is not in a turn the session shows. It may be on a rewound branch or be a hidden line. Find the turn with `outline` or `find`.
- **`id prefix '…' matches N turns`**, **`'…' matches N sessions`**: use more characters.
- **`turn #n has m tool calls`**: the `.k` is out of range; `read` that turn to see its calls.
- **`--from comes after --to`**: swap them.
