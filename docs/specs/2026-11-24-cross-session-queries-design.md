# Cross-session queries — design

## Problem

An agent asked what many sessions show (a pattern across all of them, everything in one project, what keeps failing, what the user keeps correcting) has no command for it. `ccm session` takes one session at a time, and looping it over files gives wrong answers as well as slow ones:

- **A third of the corpus is copied history.** A fork or a resume carries its parent's turns: 58,420 of 176,900 turns (33%) and 7,050 of 20,443 typed prompts are copies of a turn in another session. 180 sessions hold copies and 143 are more than half copies. A per-file loop counts "merge" 137 times; it was typed 104 times.
- **Counting needs a query engine, not a reader.** "Which commands fail most", "which skill's calls fail most", "what did I type after interrupting" are group-bys and joins. Only `info` and `chunks` print JSON, so today an agent parses text.
- **The useful facts are not in the conversation text.** Claude Code records how long each reply took, which hook ran and whether it blocked, why a compaction fired, which skill a reply is attributed to, the API message each line belongs to, and whether a prompt was typed, queued or accepted from a suggestion. The transcript view hides all of it as machinery.
- **Reading everything is out of reach, and unnecessary.** The rendered conversation is about 111M tokens with copies removed (results 73M, call inputs 26M, prose 12M). Everything the user typed is 0.29M.
- **Agents already do this by hand.** 587 shell commands in 67 sessions read `~/.claude/projects/**/*.jsonl` with python, jq and grep.

Basis: measured 2026-11-24 on `~/.claude/projects` with a prototype that renders every session through the reader and loads SQLite; the copy counts are from the built store on 2026-11-25 (1,354 sessions), whose content key is stricter than the prototype's. 1,350 sessions, 5.14 GB, 2026-04 to 2026-11. With copies removed: 118,480 turns, 13,393 typed prompts, and 147,867 tool calls by the agent, of which 5,238 failed and 183 were declined by the user. 4,907 subagent transcripts (4.27 GB) and 190 workflow runs sit beside them. Apple M5 Pro, 15 cores.

## What the sessions answer

Each row ran on this corpus in under a second, copies left out. These are the question families the commands and reports below are built around.

| Question | What it showed here |
|---|---|
| Which calls fail, and why? | One SQL tool fails 12.8% of 9,879 calls, 939 of them `column "…" does not exist`: guessed column names. Three other query tools fail 12–16% of the time. A log-query tool returned 504 ×256. The harness blocked `sleep` ×136. Piping something that is not JSON into `python3 -c 'json.load…'` ×192. `Edit` or `Write` before `Read` ×77. zsh's `== not found` in 167 results across 85 sessions. `timeout`, which macOS does not ship, in 306 commands, 297 of which did not report a failure. |
| Where did I stop the agent, and what did I say next? | 506 interrupts in 267 sessions and 183 declined calls. One correction about a deploy step was typed after an interrupt in three sessions within a week. |
| What do I type again and again? | One three-word request ×163 in 155 sessions, "merge" ×104, a five-word status update ×87, a request to check a reviewer's comment ×29 in 26, "proceed with everything based on your best judgement" ×27. |
| What does the agent ask me, and how long does it wait? | 618 questions; the median waits 1.9 minutes and 25 waited over an hour; the commonest header is "Scope" (×31). |
| Which skills earn their place? | Calls in replies that invoked one lookup skill fail 10.8% of the time; for a brainstorming skill, 2.4%. |
| What fills the context? | `Read` results are 8.6M tokens; one file was read 48 times in one session; 46 sessions compacted, the automatic ones at about 956K tokens. |
| Where does the time go? | 1,069 hours of agent turns (p50 1.4 min, p90 8.6 min); one cloud CLI subcommand took 28 hours over 4,116 calls (median 9 s, p99 300 s). |
| What did it cost? | 145M output tokens and 48.5B cache-read. Adding up every line's `usage`, as the transcript's stats bar does, overstates output about 2.7×. |
| What do my hooks block? | One project's guard hook stopped 45 calls. |
| How was this handled before? | A regex over every session's rendered text, hits grouped by session: about 1 s for all 1,350. |

A question that needs judgment rather than counting ("what do my corrections have in common") is answered by reading; that is `2026-11-24-cross-session-workflows-design.md`.

## Decisions

- **Home:** a `sessions` command group beside `session`. Singular reads one conversation; plural asks across them. `ccm --print` goes, and `make print` runs `sessions list` in its place.
- **Claude Code sessions only.** The store reads `projects/*/*.jsonl` under the Claude root. An Antigravity CLI session is read one at a time with `ccm session`.
- **Rows are stored per session and checked per file.** A SQLite file in the cache directory holds each session's rows. Every command first compares every transcript's size and modification time with what was stored and re-reads the ones that changed, so nothing is answered from a session whose file has moved on. Checking 1,354 files takes a few milliseconds, re-reading the largest session (89 MB) 0.12 s, building everything 2.3 to 2.8 s.
- **Nothing that depends on two sessions is stored.** Which turn is a copy, which session a fork came from and the short ids are worked out when a command runs (0.4 s for everything), so a session's stored rows depend only on that session's file.
- **Scope is a filter.** `--project`, `--since`, `--until` and `--session` narrow the views every command reads. The store always holds every session, so a copy is recognised whatever the scope.
- **Rows come from the reader.** They are built from the reader's `Doc`, so each carries an address `ccm session show` accepts, and the transcript stays the only source of truth: deleting the store loses nothing.
- **It holds where and how much, with enough text to classify.** Prompts and prose whole, call inputs and results capped (see "Text kept"). Bodies stay in the transcript, one `show` away.
- **Copies are marked and left out by default.** A turn is a copy when another session holds a turn with the same content key and comes first. A session whose `forkedFrom` stamp names the other comes after it; otherwise the one whose file was created first comes first; then the smaller id. `--copies` brings copies back.
- **SQL is the query language.** Agents write it fluently, and group-bys and joins are what these questions are. The contract is a set of views, printed by `sessions schema`.
- **`sql` only reads.** An authorizer allows `SELECT`, column reads and function calls and refuses everything else.
- **`find` searches whole bodies.** `sessions find` renders the sessions the tables name as in scope and runs the reader's own search, not a search of the capped text, so a hit means what it means in `session find`.
- **Reports are saved queries.** One SQL statement each over the public views, compiled into the binary, printed by `--sql` so an agent can adapt one, and run against a fixture in the tests.
- **Every answer says what it did not read.** The first lines of each command's output give the scope, the subagent and workflow transcripts beside the sessions in it, and the sessions that failed to load.
- **A separate crate.** `crates/query` (`rusqlite` with bundled SQLite, the build `core` already uses for Antigravity sessions, and `rayon`) depends on `core`; the CLI depends on it, and the app does not. It turns on `serde_json`'s `preserve_order`, so the JSON it stores has the same key order whether the CLI is built alone or with the app, which turns that feature on for the whole workspace.

Basis:

- Ownership: 98 of 99 forks that carry a stamp start in the same second as their parent, so start time cannot order them, and ordering by id made the fork the owner in 49 of 99. File creation time put the parent first in 99 of 99. `sessionId` is rewritten on every copied line (708,666 lines, none naming another session), so it cannot be used.
- Content, not id: 286 prompts sit in forks that rewrote their message ids.
- Read-only: without the authorizer, `ATTACH` and `VACUUM INTO` each wrote a file from the query connection; with it both are refused, with `INSERT`, `PRAGMA` and `load_extension`.
- Engine: the prototype (core, `rusqlite` bundled, `rayon`) builds cold in 15.7 s, and the corpus is about 680K rows, small for an analytical engine.

## The tables

### Views

| View | One row per | Columns |
|---|---|---|
| `sessions` | session | `sid`, `id`, `project`, `cwd`, `branch`, `title`, `started`, `ended`, `turns`, `copied`, `prompts`, `calls`, `failed`, `compactions`, `abandoned`, `subagents`, `workflows`, `in_tok`, `out_tok`, `cache_write`, `cache_read`, `read_chars`, `forked_from`, `versions`, `error` |
| `turns` | turn the transcript shows | `sid`, `n`, `id`, `at`, `ts`, `project`, `kind`, `text`, `chars`, `copy`, `reply_n`, `model`, `effort`, `skill`, `version`, `calls`, `failed`, `in_tok`, `out_tok`, `cache_write`, `cache_read` |
| `prompts` | thing the user typed | `sid`, `n`, `at`, `ts`, `project`, `kind`, `source`, `after_interrupt`, `text`, `chars`, `reply_to`, `last_call` |
| `replies` | trigger and the work done in answer to it | `sid`, `n`, `at`, `ts`, `project`, `trigger`, `turns`, `calls`, `failed`, `out_tok`, `duration_ms`, `closing` |
| `calls` | tool call the assistant made | `sid`, `n`, `k`, `at`, `ts`, `project`, `tool`, `summary`, `input`, `input_chars`, `program`, `programs`, `path`, `is_error`, `rejected`, `signature`, `result_head`, `result_tail`, `result_chars`, `result_lines`, `duration_ms`, `meta`, `skill`, `model` |
| `questions` | question the assistant asked | `sid`, `n`, `k`, `q`, `at`, `ts`, `project`, `header`, `question`, `options`, `answer`, `rejected`, `wait_ms` |
| `events` | harness event | `sid`, `n`, `at`, `ts`, `project`, `type`, `data` |

Two narrower views save the common filters: `commands` (calls to `Bash`, with `command`) and `failures` (`is_error = 1 and rejected = 0`).

Conventions that hold in every view:

- `sid` is the shortest prefix of the session id, 8 characters or more, that no other session shares.
- `n` is the turn's ordinal, the `#n` the reader prints, and `k` a call's number within its turn. Every view names them `n` and `k`, so views join on `(sid, n)` and `(sid, n, k)`.
- `at` is the pair to paste after `ccm session show`: `59a0dc6a 654b9adc.1`. It uses the turn's id, which holds while the session grows or rewinds. The 343 turns that have no id (API errors and system lines) use the ordinal, which holds until the session rewinds.
- Timestamps are UTC, ISO-8601 with milliseconds and `Z`, so they compare as text. `ago('14d')` returns one.
- `*_tok` are tokens the API reported, `*_chars` are characters, and `tok(chars)` estimates tokens from characters.
- Flags are 0 or 1. A value Claude Code did not record is NULL: a call with no result yet has NULL `is_error`, `result_chars` and `duration_ms`.
- `input`, `programs`, `options`, `versions`, `meta` and `data` are JSON.

What the columns mean:

- **`sessions`** describes the whole session as `session info` does, whatever the scope. `copied` is how many of its turns are copies. `prompts` counts its rows in `prompts`, and `failed`, here and in `turns` and `replies`, counts calls that are in `failures`: a call the user declined is not one. A session that failed to load has a row with its `error` and NULL counts. `cwd` is the directory the session was started in (the one whose encoding is its project directory's name) and `project` its last component. `branch` is the last branch it was on. `read_chars` is what `session read` prints at `--detail calls`. `forked_from` is the session its stamp names, else the owner of its first copied turn. `error` is why it could not be loaded.
- **`turns.kind`** is the reader's label (`user`, `command`, `bash`, `assistant`, `task`, `recap`, `error`, `system`, `summary`) plus `interrupt` for the marker Claude Code writes when the user presses Esc. `text` is whole: what was typed, the assistant's prose, a `!` command, or a task notice with its report. `reply_n` is the trigger this turn answers.
- **Tokens** count each API message once, at the first turn that holds it. Usage on rewound branches is not counted.
- **`prompts.kind`** is `user`, `command` or `bash`. `source` is `typed`, `queued`, `suggestion_accepted` or `sdk`, and NULL where the version did not record it. `reply_to` is the closing text of the reply it answers, when that reply ended on text, and `last_call` the tool and summary of the last call made in that reply; both are read from `turns` and `calls`, not stored again. `after_interrupt` is 1 when an interrupt marker stands between the reply and the prompt. Answers to the assistant's questions are in `questions`.
- **`replies`**: a reply is the assistant's turns from one trigger to the next. A trigger is a prompt or a task notice (`trigger` says which), and a prompt typed while the agent works starts a new reply. `duration_ms` is Claude Code's own `turn_duration`, when it recorded one. Replies are stored, since a reply belongs to one session; `closing` is read from `turns`.
- **`calls`** holds only calls the assistant made. A `!` command is a prompt of kind `bash`, and a task notice is a turn of kind `task`. `duration_ms` runs from the call to its result: it includes the wait for approval when permissions are on, and for `AskUserQuestion` it is the wait for the user. `meta` holds the scalar facts of Claude Code's structured result: `interrupted`, `timedOutAfterMs`, `persistedOutputSize`, `backgroundTaskId`, `agentId`, `resolvedModel`, `isAsync`, `workflowName`, `userModified`.
- **`questions`** is written at load from an `AskUserQuestion` call's structured result, one row per question (`q` numbers them). `answer` is NULL when the result carries no structured answers; the call's `result_head` then has the text.
- **`events.type`** is one of `turn_duration`, `stop_hook`, `hook`, `compaction`, `refusal`, `pr_link`, `plan_exit`, `edited_file`. `n` is the turn the event follows, NULL for one written before the first turn (a session-start hook), and `data` its fields (`durationMs`, the hook's command and output, the compaction's trigger and the size before it). `hook` is every `hook_*` attachment but `hook_additional_context`, with its kind as `outcome`. A `pr_link` is kept once per pull request, and an event on a rewound branch is left out. A hook that blocks a call is not an event: Claude Code records it as the call's failed result (`PreToolUse:Bash hook error: [<command>]: …`), which is where the `hooks` report reads it.

Functions: `x REGEXP 'pattern'` (the reader's regex, case-insensitive, compiled once per statement), `regexp_substr(text, 'pattern')` (the first match, or its first group when the pattern has one; NULL when there is none), `one_line(text, n)`, `tok(chars)`, `ago('14d')`.

Basis:

- Tokens: every line of one API message carries the same usage (30,307 multi-line messages in 268 sampled files across 81 versions, none differing), so any line serves. Rewound branches hold 0.2% of output tokens here.
- Synthetic calls: the reader's `Doc` models a `!` command and a task notice as a turn with one call so that `show` can print them; here that is 179 and 3,617 rows.
- Triggers: 12% of calls (18,427) follow a task notice, not a prompt. Durations are recorded for 15,586 of 18,005 replies.
- Approval wait: 0.3% of calls here ran with permission prompts on.
- Questions: 25 assistant turns hold more than one `AskUserQuestion` call, and the result text has no stable shape.
- Sources: of 13,393 typed prompts, 12,371 are `typed`, 386 `suggestion_accepted`, 73 `queued`, 50 `sdk` and 513 unrecorded.

### Text kept

| What | Kept |
|---|---|
| Prompts, prose, task reports, answers | whole |
| A call's `summary` | one line of at most 200 characters |
| A call's `input` | each string cut at 500 characters, so the JSON stays valid |
| A failed result | first 1,200 and last 600 characters |
| Any other result | first 300 characters |
| An event's `data` | each string cut at 400 characters |

Cuts fall on character boundaries. `input_chars`, `result_chars` and `result_lines` are of the whole. About 275 MB of text for this corpus (estimated from the prototype's column sizes).

### Derived columns

**`programs` and `program`.** The command line is split at `&&`, `||`, `;`, `|` and newlines, outside quotes and heredoc bodies. Each piece loses a leading `(` or `{`, environment assignments and the wrappers `sudo`, `env`, `time`, `command`, `exec`, `nohup` and `timeout <n>`; a loop header (`for … do`, `while … do`, `until … do`) is dropped and its body kept. What is left gives one name: the base name of the first word, plus its subcommand, the first argument that is neither a flag nor a flag's value (`git -C <dir> status` is `git status`), when the first word is a multiplexer (`git`, `cargo`, `make`, `npm`, `pnpm`, `yarn`, `bun`, `gh`, `docker`, `kubectl`, `brew`, `go`, `uv`, `gcloud`, `aws`, `ccm`, `proj`, `ui`). `programs` is those names in order. `program` is the first that is not `cd`, `echo`, `printf`, `export`, `set` or `source`, or the first of all when there is no other.

| Command | `programs` | `program` |
|---|---|---|
| `cd /repo && cargo test 2>&1 \| tail -5` | `["cd","cargo test","tail"]` | `cargo test` |
| `echo "== status"; git -C /repo status --short` | `["echo","git status"]` | `git status` |
| `for i in $(seq 1 40); do kubectl get pods; sleep 2; done` | `["kubectl get","sleep"]` | `kubectl get` |
| `python3 - <<'EOF'` … `EOF` | `["python3"]` | `python3` |
| `timeout 110 git log origin/main` | `["git log"]` | `git log` |

**`signature`.** From a failed result that the user did not decline: drop the harness's own lines (`Exit code N`, `[rerun: …]`, `Shell cwd was reset …`, the `<tool_use_error>` wrapper) and a brace-delimited dump at the end, take the last line left that has a letter, blank digit runs to `N`, quoted strings to `"…"`, absolute paths to `/…` and hex ids of 8 or more characters to `…`, and cut at 120 characters. It is a grouping key, not a diagnosis: `failures` prints three addresses per group so a bad grouping shows.

| Result ends | `signature` |
|---|---|
| `MCP error -32000: ERROR: column "job_id" does not exist` | `MCP error -N: ERROR: column "…" does not exist` |
| `(eval):1: command not found: timeout` | `(eval):N: command not found: timeout` |
| `json.decoder.JSONDecodeError: Expecting value: line 1 column 1 (char 0)` | `json.decoder.JSONDecodeError: Expecting value: line N column N (char N)` |
| `ERROR: column "kind" does not exist`, a blank line, then `Error {` … `}` over 40 lines | `ERROR: column "…" does not exist` |

**`rejected`.** The result starts with the harness's sentence for a declined call (`The user doesn't want to proceed with this tool use`) or its interrupt marker (`[Request interrupted by user for tool use]`).

**`skill`.** The `attributionSkill` on the turn's first line. It marks the reply that invoked a skill and lapses after it.

**Content key.** A hash of the turn's timestamp at full precision, its kind, its text and the tool-use ids of its calls. A turn with no timestamp has none and is never a copy.

Basis: 9,416 of 92,740 shell commands start with an `echo` header, which is why `program` skips it. Skill attribution is on 87% of the turns in a reply that invoked a skill and 0.6% of the turns in later replies. The prototype keyed copies on timestamps cut to the second and on text alone, which paired unrelated turns: 611 assistant turns with no prose that ran in the same second in different sessions, which is how it found 410 sessions holding copies where the content key finds 180. The dump rule: one SQL tool prints the database's error on its first line and a debug print of the error struct under it, and 1,107 of its failures grouped under `"…",` (the struct's last field) until the dump was skipped.

### Where the extra facts come from

The reader's `Doc` gives turns, calls, inputs, results and errors. The rest is on raw lines the event model does not keep: `message.id` and `usage`, `version`, `attributionSkill`, `promptSource`, the `turn_duration`, `stop_hook_summary`, `compact_boundary` and `model_refusal_fallback` system lines, the `hook_*` and `queued_command` attachments, `pr-link` lines, and the tool-use id that ties a call to its result's timestamp and structured fields. `event.rs` gains those fields, so one parse feeds the renderer and the tables, and `Call` carries its tool-use id. The file's creation time comes from the filesystem.

Basis: a census of 191 sampled files. The prototype read these in a second pass over each file (6.2 CPU-s of its 18.3), which a single parse removes.

### Sync

1. Open `<cache dir>/claude-code-manager/sessions-<root hash>.db`, mode 0600. `$CLAUDE_CODE_MANAGER_CACHE_DIR` names another directory. A `user_version` other than the binary's deletes it.
2. Stat `projects/*/*.jsonl`. A file is current when its path, size and modification time are the ones stored.
3. Take the write lock with `BEGIN IMMEDIATE`, stat again, then parse and render what is still stale in parallel while one thread deletes those sessions' rows and the rows of files that are gone, and inserts. A sync that wrote folds the WAL back into the store, so a first build is not kept on disk twice.
4. Work out copies, `forked_from` and `sid` for this command, and answer.

WAL mode lets a query run during a write. A second command waits up to 10 s for the first's sync and then stats again, since the first has usually done the work.

A session that fails to parse, or panics in render, keeps a row with its `error` and no turns. Every command's header counts them and `ccm sessions cache --errors` lists them. Catching the panic relies on the workspace not setting `panic = "abort"`.

`ccm sessions cache` prints the file, its size, the session count and the version; `--rebuild` and `--drop` do what they say.

## Commands

Samples show the proposed layout with this corpus's numbers.

**Scope.** `--project <text>` keeps sessions whose `cwd` contains the text, whatever its case, so a repo's name also matches sessions started in its worktrees. `--since` and `--until` take an age (`7d`, `36h`) or a local date or date-time; a bare date is the start of that day for `--since` and its end for `--until`. They filter turns, calls and events by their own timestamp, and a session is in scope when it has a turn in it. `--session <id>` may repeat. `--copies` includes copied turns. A session with no turn in scope is out of it, so a fork that was never continued is listed only with `--copies`; a session that failed to load is in scope whenever the project and session filters admit it.

**Header.** The first lines give the scope's totals and what was left out, as in the `list` sample. With `--json` or `--csv` they go to stderr, so stdout parses.

**Budget.** `list`, `find`, `prompts`, `sql` and `report` print up to `--budget` tokens (6,000 by default) or everything to `-o <file>`. `list`, `find` and `prompts` stop at a whole entry and end with the command that continues: the same command with `--after <cursor>`, the cursor being the last entry printed (`<sid>` for `list` and `find`, `<sid>/<n>` for `prompts`). `sql` and `report` have no cursor: output is cut at the budget with the total row count, and the way on is a narrower query or `-o`.

### `sessions list`

```
ccm sessions list --project claude-manager --since 30d
23 sessions · 258 prompts · 2,259 calls, 46 failed · 7 hold copied turns
not read: 102 subagent transcripts, 5 workflow runs
sid       last active  prompts  calls  failed  read        title
f2999a05  11-22 06:23       33    286       6  ~30.4K tok  merge
2d79ac2f  11-22 05:24       32    244       9  ~35.7K tok  link the skill at global level instead
8a6f15bd  11-21 23:23       23    214       2  ~23.9K tok  I want to be able to continue and split work in different s…
```

`prompts`, `calls` and `failed` count what is in scope, copies left out. `read` is the whole session at `session read --detail calls`. `--sort recent|size|failed|prompts`, ties by `sid`; `--json`.

### `sessions find <pattern>`

The reader's `find` over every session in scope: the same pattern rules, `--in`, `--role`, `--tool`, `-F`, `-s`. Hits are grouped by session, sessions oldest first.

```
ccm sessions find 'force-push' --project claude-manager --until 2026-11-23
12 matches in 1 session (prose 10 · calls 2 · results 0) · 4 more in copied turns, skipped
59a0dc6a  claude-manager-latest  06-24 → 09-14   12 in 8 turns
  #2018 654b9adc prose   …s pushed, no collaborators, no forks. After the first push it means a force-push and broken clones.
  #2018 654b9adc.1 call  …but every clone downloads ~32MB forever, and fixing it later needs a force-push.","label":"Push as-is"}],…
  more in that session: ccm session find 59a0dc6a force-push
```

`--max` sets the hit lines per session (2 by default). `--count` prints one line per session; `--by project|day` totals them.

### `sessions prompts`

What the user typed across the scope, sessions oldest first, each prompt with what it answers.

```
══ 331e8bc0 · claude-manager · 11-10 → 11-11 · 25 prompts
331e8bc0 1ff08781 #16 · 11-10 15:21 · after-interrupt
  last call: ▸ Bash sysctl -n hw.ncpu hw.memsize && ls docs docs/superpowers docs/superpowers/specs | tail -60 && wc -l crates/app/src/*.rs…
  > please use cheaper agents like opus or sonnet for the workflow
```

A `reply:` line carries the end of the reply being answered when there is one, and an `answer:` block the user's answer to a question. The address leads each block and the user's words sit directly under it. `--context <chars>` sets how much of the reply is shown (default 300), `--full` prints prompts whole (the reader's 600 characters otherwise), `--grep <regex>` and `--after-interrupt` narrow it.

### `sessions sql <query>` and `sessions schema`

```
ccm sessions sql --project claude-manager --since 30d "select program, count(*) n, sum(is_error) failed from commands group by 1 order by failed desc, n desc limit 5"
program   n    failed
python3   283  13
cat       107  3
ui eval   55   3
echo      38   3
printf    4    3
```

Text output cuts each cell to one line (`--width`, default 120); `--json` and `--csv` do not. A query stops at 10 s with a message that names the fix (narrow the scope, add a `limit`); the regex engine runs in linear time, so one call cannot outlast the limit. `sessions schema` prints the views, their columns with one line each, the functions and six worked queries, in about 700 tokens.

### `sessions report [<name>]`

Without a name, lists them. With one, runs it in scope; `--sql` prints the query instead.

| Report | Answers |
|---|---|
| `activity` | sessions, prompts, calls, failures and tokens by project and week |
| `failures` | failed calls by tool or program and signature: count, sessions, last seen, its three latest addresses |
| `silent` | commands that reported success but printed a shell error (a missing command, a bad glob, a missing file): the error, count, sessions, programs, last seen, three addresses |
| `stops` | each interrupt and declined call: what was running, what the user typed next, their reason |
| `repeats` | prompts typed many times, with session counts |
| `questions` | what the agent asked, the answer, the wait |
| `skills` | each skill: invocations, the calls and failures in the replies that invoked it, output tokens |
| `tools` | each tool and program: calls, error rate, wall time, result tokens |
| `rereads` | files read more than once in a session, most first |
| `compactions` | each compaction: its trigger and the size before it |
| `usage` | tokens by day, project and model |
| `hooks` | hook blocks and errors by hook |

`failures` prints when each signature was last seen, so a problem that has stopped recurring reads differently from a live one. `silent` exists because `is_error` is the exit status of the last command in a pipeline: of 241 commands here that printed `command not found: timeout`, 237 were piped into `tail`, `head` or an `echo` and recorded as successes, so `failures` holds 4 of them. It reads the first 300 characters of a result, which is all the store keeps of one that did not fail, and finds 1,053 bad globs (`no matches found`), 372 missing files and 283 uses of `timeout`, the last on 2026-10-29. `stops` reads interrupts from `turns`, so one with no prompt after it still shows (14 of 506 here).

## Skill

`skills/session-read/SKILL.md` keeps the one-session ladder and gains a fourth case, "the question spans many sessions", which points at `across-sessions.md` beside it: scope with `sessions list`; count with `report` or `sql`; locate with `sessions find`; read the user's side with `sessions prompts`. The description adds the trigger: what the user's sessions show across conversations, and how something was done before.

## Found while measuring

- **`tree::segments_with_leaf`'s `root_of` was quadratic**, and its twin in `raw::segments`: the memo was read only for the node a walk started from. With the walk stopping at the first cached node, `ccm session find` on session `59a0dc6a` (49 MB) takes 0.10 s against 2.87 s, and all 1,350 sessions parse and render in 12 CPU-s. The numbers in this spec rest on that fix.
- **Four sessions panicked the reader.** `display::workflow_label` sliced a Workflow script's `meta` at byte 4,000, inside a multi-byte character. It cuts at the character boundary at or below it, and all 1,354 sessions load.
- **The transcript's token totals counted each API message once per line**, about 2.7× too high for output. `render::UsageOnce` adds a message's usage the first time its id is seen and serves both callers, each over its own span: the stats bar over the active segment (across tail reads too), the tables over every turn.
- **Rendering copies image bytes that the tables never use.** `RenderedImage::from_source` clones each base64 payload and `Doc` keeps only the count. It is part of the build times below.

## Testing

- A property test: for any sequence of appends, new sessions, deletions and forks, syncing gives the same rows as building from nothing.
- A property test: under any scope, a command returns the rows of the unscoped command that fall inside it.
- Inline snapshots of the rows stored from one fixture, with a hash of the schema and every stored row pinned beside the version constant (`store::ROWS_HASH`), so a change to what is stored fails until the version moves.
- Copies: a fork with a stamp; a fork that starts in the same second as its parent and has no stamp, decided by creation time; a fork with rewritten message ids; a turn with no timestamp. Counts do not double.
- Tokens: split lines of one message count once.
- `calls` has no `!` command and no task notice; a reply ends at the next prompt or task notice.
- `questions`: several questions in one call, several calls in one turn, and a result with no structured answers.
- Tables of real command lines and failed results with the `programs`, `program`, `signature` and `rejected` expected of each.
- Every text cap with a multi-byte character across it.
- A file whose last line is half written loads up to the last whole line and is re-read when it grows.
- A session whose render panics is stored with its `error`, the rest load, and the header counts it.
- `sql` refuses `ATTACH`, `VACUUM INTO`, `INSERT`, `PRAGMA` and `load_extension`, and stops at its time limit.
- Every report runs on the fixture and its rows are a snapshot.
- Following `--after` to the end prints exactly what `-o` writes.

## Known cost

| What | Measured |
|---|---|
| A command with nothing to re-read (stat 1,354 files, work out copies, count the header, `list`) | 0.24 s |
| Re-read the largest session (89 MB) | 0.12 s |
| Build everything | 2.3 to 2.8 s over four runs, 0.6 to 0.7 GB at peak |
| Regex search over every session (`sessions find`) | 1.2 s |
| The reports | 0.2 to 0.5 s; `activity` 1.3 s |
| Store size | 399 MB: `calls` 237, `turns` 128, `events` 20, indexes 12 |

Measured 2026-11-25 on 1,354 sessions with the release build. The prototype's `WITHOUT ROWID` tables left half its file empty (443 of 813 MB in `calls`): wide rows in a clustered index split pages. The store uses ordinary rowid tables with an integer session key, the wide text columns last, and a covering index on the content key, so working out copies never reads a turn's text.

These are release-build numbers. `crates/query`, `rusqlite`, `libsqlite3-sys`, `rayon` and `rayon-core` get `opt-level = 3` entries under `[profile.dev.package]`, as the parse crates have, or a dev build runs far slower. `discover()` over the same sessions took 5.4 to 5.5 CPU-s before `event.rs` gained its fields and 5.5 to 5.7 after (three runs each), so the app's startup parse is unchanged within noise.

## Build order

1. The three fixes in TODOS.
2. The store and its sync, with `list`, `sql`, `schema`, `report` and `cache`. Every counting question in the table at the top is answerable.
3. `find`, `prompts` and the skill's fourth case.

## Later

- **Subagent and workflow transcripts.** 5,430 transcripts of subagents and workflow agents hold 145,784 tool calls, 39% of all calls as stored, and 32M output tokens. Until they are loaded, every header says how many were not read. They come in as sessions with a `spawned_by`, which is not `forked_from`: a subagent copies no history. They are addressed by the reader's planned `agent:<id>`.
- **Antigravity CLI sessions.** They render through the same `Doc`, so their turns and calls could be rows; the harness facts (durations, hooks, compactions) have no counterpart to read yet.
- **The app uses the store.** Discovery parses every file at startup (5.7 s here) and global find scans raw lines with its own matching rules; both become queries.
- **Branch scope.** A session changes branch as it goes, so a `--branch` flag needs the branch of each turn, not of the session.
