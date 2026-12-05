# Session reader CLI — design

## Problem

An agent handed a session id, or two message ids, should be able to answer any question about that conversation without loading the file. Reading the file directly fails for these reasons:

- **The file is mostly not conversation.** In a 49 MB session (`59a0dc6a`), about 6 MB is conversation. The rest is base64 images (10.4 MB), thinking signatures (5.5 MB; the thinking text is empty in 1,318 of 1,338 blocks), `toolUseResult` copies of tool output (4.6 MB), system-reminder attachments (5.5 MB) and file-history snapshots (6.2 MB).
- **Grep works on the wrong unit.** One line is one JSON event, so a hit returns the whole line, and the same text exists up to four times (the result, its `toolUseResult` twin, a compaction recap, an abandoned branch).
- **`surgery extract` has two zoom levels.** For that session the outline is 37K tokens and the full text 1.4M, with nothing between, no search, and no way to fetch one tool result. It reads raw lines, so it also misses results of parallel tool calls (they sit off the main path) and prompts typed mid-turn (`queued_command` attachments).
- **A quarter of sessions don't fit one context.** Over the 300 most recent sessions, the extracted text (tool text capped at 4K chars) is p50 40K tokens, p90 170K, p99 512K, max 860K.
- **Agents already do this by hand.** Past sessions hold 549 hand-written python/jq/grep commands against `.jsonl` transcripts, against 50 sessions that used `surgery extract`.

Basis: measured 2026-11-22 on `~/.claude/projects` (6,900 transcript files, 9.5 GB).

## Decisions

- **Home:** a read-only `session` command group in the `claude-code-manager` binary, which is also installed as `ccm`. `surgery extract` stays as it is; `session-harvest` navigates with `session` commands and `session-surgery` points at them for finding a range.
- **Built on the app's renderer.** The reader takes `render_session`'s turns, so it shows what the app shows and an id copied from the app always resolves. All segments are read (each tree's main path, oldest first). Abandoned branches are not read; `info` counts them.
- **A turn is what the app draws as one block,** not a whole reply: a system-reminder line ends an assistant turn, so one reply to one prompt is usually several turns (`59a0dc6a` has 2,878 turns for 333 prompts). `outline` puts a reply's consecutive turns in one entry.
- **Everything printed is addressable.** A turn is its ordinal (`13`, printed `#13`) or the first 8 hex digits of its head uuid (longer when that is ambiguous in the session); any uuid inside the turn, or a prefix of one, resolves to it. A tool call is `<turn>.<k>`, the k-th call in that turn, counted from 1. Ordinals have at most 6 digits and ids at least 8, so the two never collide.
- **Ranges** are `--from <addr> --to <addr>`, inclusive, either end optional. A call address slices inside a turn: text before a call travels with that call, and text after the last call with the last call. A range may cross a compaction boundary.
- **Every command has a token budget and reports what it left out.** The default is 6,000 tokens, because a Bash result larger than about 30K characters is spilled to a file and the agent sees a 2 KB preview (measured). Output that hits the budget stops at a turn or call boundary and ends with the command that continues it. `-o <file>` writes the whole output to a file and prints a receipt (path, tokens, lines) for reading with the Read tool, which does not clip long lines (measured with a 5,000-character line).
- **Sizes are estimated tokens,** characters ÷ 4, printed as `~12.3K tok`.
- **Elision is explicit.** Anything cut carries its size and the command that fetches it: `…[+2.1K tok · ccm session show 59a0dc6a 8fa93966.4]`. Images print as `[image]`. A compaction recap (the "continued from a previous conversation" turn) prints as one line in `read` and is skipped by `find`, since it repeats what the earlier segments hold.
- **A session is named** by its id, a unique prefix of one, or a `.jsonl` path. Continuation hints use the 8-character prefix when no other session shares it.

## Commands

Samples are real output for `59a0dc6a`. `<s>` is the session. Every command except `info`, `show` and `chunks` takes `--budget` and `-o`; every command except `info` and `show` takes a range.

### `info <s>`

How big the session is and which command to read it with.

```
session  59a0dc6a-b2a0-46a7-8533-27305b978f32
title    claude-manager-latest
project  /Users/zillydev/my/Dev/Personal/claude-manager · fix/hosted-liveness
span     2026-06-24 15:11 → 2026-09-14 21:39
turns    2,878 (333 prompts) · 2,608 tool calls, 66 failed · 4 compactions
tools    Bash 1783 · Edit 378 · Read 162 · Write 88 · AskUserQuestion 51 · TaskUpdate 37 · +13 more
models   claude-opus-5 · claude-fable-5 · claude-fable-5-1
not read 13 messages on abandoned branches
sizes    read --detail prose ~217K tok · calls ~327K tok · results ~1.1M tok · full ~1.5M tok   (file 49.3 MB)

segments
  1  #1–#306  06-24 15:11 → 07-07 19:55  ~52.5K tok  can you explain what this active path means. I did not understand why …
  2  #307–#749  07-07 17:33 → 07-25 19:56  ~46.6K tok  did you introduce some new bug. in this session, in the manager tab, …
  …

next     too large to read whole (~327K tok at --detail calls)
         locate: ccm session prompts 59a0dc6a · ccm session outline 59a0dc6a · ccm session find 59a0dc6a <pattern>; fetch: ccm session show 59a0dc6a <id>
         a question about the whole session: ccm session chunks 59a0dc6a → 7 chunks of about 50K tok
```

`sizes` is what `read` prints at each `--detail`. A session with subagents, workflow runs or a swarm also prints `kind` and a `children` line (see `2026-12-05-session-reader-trees-design.md`). `next` has three forms: the session fits one call (up to 6K tokens at `calls`), it fits a file (up to 40K), or it needs locating and chunking. `--json` gives the same facts.

### `prompts <s>`

What the user typed, in order: prompts, slash commands, `!` commands and answers to `AskUserQuestion`. Each is cut to 600 characters unless `--full`.

```
#332 bcdde20e 07-07 20:10
nevermind, I was in compact mode. then there's a bug in compact mode. I can't see the latest agent message even after the agent is finished

#333 7d57d390 07-08 03:23
merge the branch for now, I'll see if the issue happens again
```

### `outline <s>`

One entry per prompt and one per reply. A reply's entry covers its consecutive assistant turns and gives the tool tally, failures, size and closing text, because the last text of a reply is its report and the first is usually "let me look".

```
── segment 2/5 ──
#307 recap ff052dbe 07-07 17:33  ~4.1K tok
#308–#327 assistant 697961fe 07-07 19:56  19 calls: Edit 9 · Bash 7 · Read 2 · Write 1 · ~9.0K tok
     ⟶ Done. The deep fix is implemented, tested, verified on your actual session, and committed to `fix/fork-compaction-overflow` (`7306cb9`). ## …
#328 user b738c95b 07-07 20:07  did you introduce some new bug. in this session, in the manager tab, I can't see any messages after "Now I understand the structures. Befor…
```

`--preview <chars>` sets the preview length (default 140).

### `read <s>`

The conversation as text. `--detail` sets how much of each tool call is shown:

| `--detail` | Tool calls | Results |
|---|---|---|
| `prose` | a tally in the turn header | none |
| `calls` (default) | one line each | a result of up to 100 characters inline, else its size; the first line of an error |
| `results` | input, capped | head and tail, capped |
| `full` | whole input | whole result |

`--cap <chars>` changes the cap for `results` (default 1,500 per input and per result).

```
── #335 assistant 71ba17d5 · 07-08 03:24 · 1 call
Merged. Now verify green on `main` and clean up the branch:
▸1 Bash: cd /Users/zillydev/my/Dev/Personal/claude-manager ⏎ cargo test 2>&1 | grep -E "test result: ok|error|FAILED" | head ⏎ git branch -d fix/fork-compaction-overflow → ~176 tok

── budget reached: #328–#335 shown, ~346 tok left · continue: ccm session read 59a0dc6a --from bf2408d5 --to bf2408d5 · or add -o <file> to write it all
```

### `show <s> <addr>`

One turn in full, or one tool call with its whole input and result. `--lines a-b` and `--grep <regex> -C <n>` take part of a long result, so a 40K-token log is never read to find one line. A result that passes the budget is paged by line.

```
── #330 assistant ee89bc8e · call 1 of 1 · Bash · 07-07 20:09
result · ~654 tok · 41 lines:
    23: 115:                tail_loop(rx, &fp, bytes_read, app_clone, label);
    28: 134:fn tail_loop(
```

### `find <s> <pattern>`

Searches the rendered conversation, so nothing matches twice and no machinery matches at all. The pattern is a case-insensitive regex (`-F` literal, `-s` case-sensitive). `--in prose,calls,results` picks where to look (default all three), `--role user|assistant` and `--tool <name>` narrow it, `--max` caps the lines (default 40). A result hit carries the line number that `show --lines` takes.

```
29 matches in 24 turns (prose 11 · calls 13 · results 5) · first 8 of 24 places shown: narrow with --in, --tool, --role or --from/--to, or raise --max
#332 bcdde20e prose   nevermind, I was in compact mode. then there's a bug in compact mode. I can't see the latest agent mes…  ×2
#905 eed49bd9.1 result  L13 …900 assistant 1 blocks SHOWN 901 user now, compact mode doesn't show the last assistant me SHOWN 902 assistant 4…
```

### `chunks <s>`

Splits a range into consecutive pieces of at most `--target` tokens (default 50k) at the given `--detail` (default `calls`), cut between turns. Only a turn larger than the target is cut inside, between tool calls. Each chunk is named by the addresses that bound it, so a plan stays valid while the session grows.

```
1/7  #1–#294  5cf6323e → 1be80814  ~49.9K tok
2/7  #295–#761  9df81513 → ac47d7cc  ~50.0K tok
…
read one with: ccm session read 59a0dc6a --from <from> --to <to> --detail calls -o <file>
```

`--json` gives `{session, title, detail, chunks: [{i, of, from, to, tokens, first_turn, last_turn, first_ts, last_ts}]}` for the workflow below.

### `files <s>` and `commands <s>`

Views that otherwise need a full read. `files` lists each path the file tools read, edited or wrote, with counts and the turns that touched it (paths under the session's directory are shown relative to it; files touched only by shell commands are not listed). `commands` lists shell commands in order with their outcome; `--failed` keeps the ones that errored.

```
R1 E5      crates/core/src/session/raw.rs  #306–#321 (6 turns)
#938 65063101.1 ERROR git mv crates/tui crates/cli && git mv crates/webui crates/app && …
```

## Reading a session that doesn't fit

Workflow scripts have no filesystem or shell access, so the lead agent runs `chunks --json` and passes the plan as `args` to `skills/session-read/session-digest.js`, started by `scriptPath` so the script travels with the skill. `args` is `{plan, question, bin, dir}`; an empty `question` asks for a general digest. Models and efforts are set in the script, so a run costs the same from any session; `readModel`, `readEffort`, `answerModel` and `answerEffort` override them.

- **Read** (Sonnet at medium effort, one agent per chunk): runs `read --from --to -o <dir>/chunk-<i>.txt`, reads the file, and returns a fixed schema: evidence for the question, each item with the turn or call it came from; artifacts verbatim (paths, commands, error text, ids); a neutral digest of the chunk; and what was open when the chunk ended. It may `show` a call when the answer is in a result.
- **Answer** (Opus at high effort, one agent): merges the chunk notes in order into one answer that cites addresses, treats a later chunk as superseding an earlier one, and lists what the notes do not settle. It writes the answer, its evidence and the gaps to `<dir>/answer.md`. It may check a detail with `show` or `find`.
- The workflow returns `{file, summary, gaps, missing}` and the lead agent reads the file. A workflow's return value is cut off when it is long (a 15-item answer lost 7,462 characters and the lead parsed the saved output with python), so the answer travels as a file. The lead checks the claims it rests on with `show` before relying on them.

Basis: run on turns #307–#749 of `59a0dc6a` as three chunks of about 16K tokens, asking which branches were merged to main and with which commits. It returned all 15 merges with the right hashes (checked against `find`), resolved two items that were open at a chunk's end and settled in the next, and took 66 s and 355K subagent tokens. That run predates the pinned efforts: both stages inherited the launching session's `high`.

## Skill

`skills/session-read/SKILL.md` holds the decision ladder: `info` first; read it whole when it fits; otherwise `prompts` or `outline` to locate, `find` and `show` to fetch; the workflow only when the question needs the whole span and the span does not fit.

## Testing

- Unit tests in `core` on small written transcripts: id resolution (ordinal, prefix, absorbed tool-result line, call address), range slicing inside a turn, the budget cut-off and that following its continuation yields the rest, every `--detail` level, the recap line, `show` paging and line filters, `find` scoping and its skip of recaps, session-prefix resolution, and chunking.
- A property test: for any shape of session and any target, reading a plan's chunks in order gives the same text as reading the range whole.
- Inline snapshots (`insta`) of `read`, `outline`, `prompts`, `show`, `find` and `chunks` on one fixture.
- Each command run against `59a0dc6a` (49 MB) and checked by eye; the workflow run as above.

## Known cost

Each command parses and renders the whole file: about 3.2 s per call on `59a0dc6a` and 1.3 s on an 89 MB session with fewer lines. A profile puts about 2.4 s of the 3.2 s in `tree::segments_with_leaf`'s `root_of`, whose memo is only read for the starting node; that is filed as its own bug.

## Later

- **Subagent and workflow transcripts.** They are 45% of all transcript bytes (5,581 files, 4.3 GB) under `<session>/subagents/`, and in workflow-heavy sessions the parent holds only briefs and reports. Read as `<parent>/<child>` documents and `tree <s>`: `2026-12-05-session-reader-trees-design.md`.
- **Digest cache.** The readers' neutral per-chunk digest does not depend on the question, so storing it by session, range and file size would let a second question about the same session skip the readers.
- **Abandoned branches** (rewinds) as a readable address.
