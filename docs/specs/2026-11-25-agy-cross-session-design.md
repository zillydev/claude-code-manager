# Antigravity CLI sessions across sessions — design

*   **Status:** Implemented; the probes are recorded below
*   **Date:** 2026-11-25
*   **Builds on:** `2026-11-24-cross-session-queries-design.md` (the store, its views and commands) and `2026-11-24-agy-cli-support-design.md` (the on-disk format and the reader)

## Problem

`ccm session` reads an Antigravity CLI (`agy`) session as it reads a Claude Code one. `ccm sessions` does not read them at all:

- **Every cross-session answer leaves Antigravity out, and does not say so.** The store stats `projects/*/*.jsonl` under the Claude root and builds rows from Claude Code's raw lines. `list`, `find`, `prompts`, `sql`, `report`, `pack` and `check` answer from that store, and the header that names what was not read counts subagent transcripts and workflow runs, not a whole provider. With only an Antigravity root, `ccm sessions` stops at `no Claude root is known`.
- **The fallback double-counts.** Looping `ccm session` over `conversations/*.db` counts a fork's copied history again. Of the 12 Antigravity sessions here, one is a fork: 10 of its 13 steps are its parent's.
- **The facts the tables need are in the database, unread.** Each step's metadata holds its creation and completion times to the nanosecond, the execution it belongs to and where it was first written. The reader takes two timestamps and the call id.
- **The views and reports name Claude Code's tools.** `commands` is `tool = 'Bash'`, `rereads` is `tool = 'Read'`, `tools` and `silent` fall back to `'Bash'`. An Antigravity shell command is `run_command` and would be in none of them.

Basis: measured 2026-11-25 with `agy` 1.5.16 on `~/.gemini/antigravity-cli`: 12 sessions (2 with no steps), 110 steps (26 `USER_INPUT`, 37 `PLANNER_RESPONSE`, 42 `GENERIC`, 5 `SYSTEM_MESSAGE`), 42 tool calls of which 1 failed, 11.6 MB on disk. All nine `ccm session` commands ran on them. That corpus holds no declined call, no canceled step, no checkpoint, no subagent and no `ask_question`; what the design says about those rests on the probes below, eleven sessions recorded under a separate home.

## What changes for the user

The samples show the proposed layout; their counts are illustrative.

```
ccm sessions list --since 2d
361 sessions (349 claude · 12 agy) · 3,171 prompts · 30,067 calls, 857 failed · 37 hold copied turns
not read: 940 subagent transcripts, 39 workflow runs
sid       provider  last active  prompts  calls  failed  read        title
99feb1af  agy       11-25 16:46        9      2       0  ~1.9K tok   General Greeting
989eba5b  claude    11-25 16:54       17    244       3  ~26.1K tok  fix the proof leak and delete the old branches
```

```
ccm sessions sql "select provider, program, count(*) n, sum(is_error) failed from commands group by 1, 2 order by n desc limit 4"
ccm sessions report failures --provider agy
ccm sessions find 'force-push' --op shell
```

Every `ccm sessions` command reads both providers by default. `--root` and `--agy-root` keep their rule: naming one root leaves the other provider out unless its root is named too.

## Decisions

- **One store, both providers.** A session is a row in `s_sessions` whichever CLI wrote it, with a `provider` column (`claude`, `agy`). Short ids, copies, scope and the header are worked out across all of them, as `ccm session` already resolves an id across both roots.
- **The same views, columns and reports.** Nothing is forked into an Antigravity variant. A fact Antigravity does not record is NULL, and `sessions schema` says which those are.
- **Tool names stay native; `op` says what a call does.** `tool` is `Bash` or `run_command` as written. A new `calls.op` (`shell`, `read`, `edit`, `write`, `ask`, `agent`, else NULL) is the same for both, and every view and report that means "a shell command" or "a file read" filters on it. A check keeps tool names out of the saved queries.
- **One row builder, two sources of facts.** The builder takes the reader's `Doc` and a provider-neutral `Facts` (what the `Doc` does not hold: durations, usage, sources, events). One extractor reads Claude Code's raw lines, the other Antigravity's steps. No rule about replies, prompts, copies or caps exists twice.
- **Copies use the content key, keyed by what each CLI can tell apart.** An Antigravity turn's key is its first step's creation time from the database, to the nanosecond, and its kind: a fork copies that time with the step, so a turn the fork cut short inside a reply is still its parent's turn. Only where the time comes from the export, cut to the second, does the key hash the turn's text and calls too, as a Claude Code turn's does. The fork's `parent_references` row is its stamp, so `forked_from` and the ordering rule need no new code.
- **A session is stale when its signature moves.** `s_sessions.sig` is one hash of what the rows were read from: a transcript's size and modification time, or an Antigravity session's four files and its summary title.
- **Subagent conversations are counted, not loaded.** Discovery's filter decides what is a session; a conversation a session spawned is in that session's `subagents` count and the header's `not read` line, as a Claude Code subagent transcript is.
- **`skill` is derived for Antigravity.** A reply that reads `…/skills/<name>/SKILL.md` is attributed to `<name>`.
- **An interrupt is a flag, not only a kind.** `turns.interrupted` is 1 on Claude Code's marker turn and on any Antigravity turn that holds a canceled step. `stops` and `after_interrupt` read the flag.
- **`--provider` is a scope flag.** It narrows every view like `--project` does.

Basis:

- Copies: the real fork (`2f95b4ef`, cut from `99feb1af` at step 9) holds 10 copied steps. Each has the parent's `metadata` and `step_payload` byte for byte, so the same creation time and call ids, and the first 10 lines of the two exports are identical. All 110 steps have a creation time with non-zero nanoseconds; the export's `created_at` is cut to the second.
- Ordering: the fork's `.db` and its parent's have the same creation time (the copy keeps it), so file creation time cannot order them. Its `parent_references` row names the parent and the cut step.
- Text out of the key: a fork rewrites `brain/<source id>` to `brain/<fork id>` in step payloads (`fork.rs`, `rewrite_step_refs`), and prose does hold such paths: session `2ed28495`'s reply links `brain/2ed28495-…/implementation_plan.md`. A fork cut inside a reply keeps a turn shorter than its parent's, whose text and calls differ; keyed by them, its copied calls counted in both sessions.
- Second-precision collisions: a server restart writes the same `[Notice] All your subagents and background tasks have been stopped…` line into every open session (seen in `99feb1af` and `2f95b4ef`).

## The store

### File and version

`<cache dir>/claude-code-manager/sessions-<hash>.db`, the hash taken over both roots' canonical paths (an absent root hashes as empty). `VERSION` is 2. A store named by the Claude root alone and holding `user_version` 1 is deleted on open, so the first run does not leave the 399 MB file beside the new one.

### What is a session

- **Claude Code:** every `projects/*/<uuid>.jsonl` under the Claude root.
- **Antigravity CLI:** every `conversations/<uuid>.db` under the Antigravity root that discovery lists: not a Desktop App import (`app_data_dir` other than `antigravity-cli`), not a conversation with a `parent_conversation_id` or a `nesting_depth` above 0, not one a session's `subagents/<child>.json` manifest names, and, for a conversation `conversation_summaries.db` has no row for yet, not one whose own `parent_references` names a spawner. `core` exposes that filter as one function, `store::agy::cli_sessions(root) -> Result<(Vec<SessionFiles>, Option<warning>)>`, which discovery, activity scanning and the store all call. Only an unsummarised conversation is opened to decide, so a command stats rather than opens.

A session with no steps has a row and no turns, so it is out of every scope, as a Claude Code session with no turn in scope is.

### Signature

| Provider | `sig` hashes |
|---|---|
| `claude` | the transcript's size and modification time |
| `agy` | size and modification time of `<id>.db`, `<id>.db-wal`, `transcript_full.jsonl` and `annotations/<id>.pbtxt` (absent files hash as absent), and the title `conversation_summaries.db` holds |

The hash is FNV-1a, the one `db_path` uses, so it is the same in every build. `sig` replaces `size` and `mtime_ns`. `conversation_summaries.db` is read once per command through `agy::summaries`. `birth_ns` is the creation time of the `.jsonl` or the `.db`.

Sync is unchanged otherwise: stat, take the write lock, stat again, load what is stale in parallel, store an `error` row for a session that fails to load or panics the reader. An Antigravity session is opened read-only through `agy::open_db_ro`, so a running `agy` is never disturbed, and a session caught mid-write is re-read by the next command because its WAL moved.

Basis: `agy` writes through the WAL, so the `.db` file alone stays old while a session runs (`discover.rs`, `FileSig`, which hashes the same four files). A backgrounded command settles in place: its row changes with no new step and no new export line, and the change lands in the WAL. Whether `agy` writes a generated title after the session's own files last change was not observed: in 4 of 4 sessions checked the summary row's `last_modified_time` is within a second of the export's last write and 9 to 30 s before the `.db`'s. The title is in the signature so the answer does not matter.

### Schema

| Table | Change |
|---|---|
| `s_sessions` | `provider text not null`; `sig int not null` in place of `size`, `mtime_ns`; `dir` is empty for `agy` |
| `s_turns` | `interrupted int not null` |
| `s_calls` | `op text` |

Every view gains `provider` beside `project`. `turns` gains `interrupted`, `calls` gains `op`. `commands` is `calls where op = 'shell'`, with `command` read from `$.command` or `$.CommandLine`. `failures` is unchanged.

## The rows

### Builder and facts

```rust
/// What a session's rows need beyond its `Doc`. Each provider fills one.
pub struct Facts {
    pub cwd: Option<String>,
    pub branch: Option<String>,
    /// The session a fork names as its source.
    pub stamp: Option<String>,
    pub versions: Vec<String>,
    /// One per `Doc` turn, in order.
    pub turns: Vec<TurnFacts>,
    /// By the call's id.
    pub calls: HashMap<String, CallFacts>,
    /// Harness events, each after the turn it follows.
    pub events: Vec<EventRow>,
    /// Usage no turn carries (an Antigravity checkpoint's), added to the session's totals;
    /// a slot the provider does not report is `None`, and so is the session's total for it.
    pub tokens: [Option<u64>; 4],
}

pub struct TurnFacts {
    /// The content key's timestamp at full precision.
    pub key_ts: Option<DateTime<Utc>>,
    /// The key hashes the turn's text and calls too, as a timestamp that may repeat does not tell turns apart.
    pub key_content: bool,
    /// The turn is only an interrupt marker: its kind is `interrupt`.
    pub marker: bool,
    pub interrupted: bool,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub skill: Option<String>,
    pub version: Option<String>,
    pub source: Option<String>,
    /// input, output, cache write, cache read; a slot the provider does not report is `None`.
    pub tokens: Option<[Option<u64>; 4]>,
}

pub struct CallFacts {
    pub called: Option<DateTime<Utc>>,
    pub answered: Option<DateTime<Utc>>,
    /// `None` leaves it to the result's text.
    pub rejected: Option<bool>,
    pub meta: Map<String, Value>,
    /// One per question, in order; `None` where there is no answer.
    pub answers: Option<Vec<Option<String>>>,
}
```

`rows::build(doc, facts)` owns what is the same for both: turn text, the content key, caps, `programs`, `program`, `path`, `signature`, question rows, replies and what each prompt answers, and the session's counts. `facts::claude(&Session, &Doc, dir_name)` reads Claude Code's raw lines; `facts::agy(&Loaded, &Doc, &turn_steps)` reads an Antigravity session's steps. `rows::of(Source)` puts a `Doc` and its facts together for either provider, and `Store::load` hands it the `Source` its provider reads.

To tie a turn to its steps, `agy::transcript::read` returns a `Reading`: the rendered session, the loaded lines and database rows, and for each rendered turn the indices of the steps it was built from. A system line, an API error and a summary have no uuid, so the map cannot be recovered from `Turn::uuids`. `Doc::from_reading` turns it into the `Doc`, what it was read from, and each `Doc` turn's steps; `ccm session` opens an Antigravity session the same way, so both read the same turns.

`DbStep` gains two fields from `metadata`: `execution` (field 12, the id of the run a step belongs to) and `origin` (field 20: the conversation and step index the step was first written as).

### Where each fact comes from

| Column | Claude Code | Antigravity CLI |
|---|---|---|
| `sessions.cwd`, `project`, `branch` | the lines' `cwd` and `gitBranch` | `trajectory_metadata_blob` (workspace, git branch) |
| `sessions.title` | the reader's | the reader's: summary title, annotation, latest prompt |
| `sessions.forked_from` | the `forkedFrom` stamp, else the first copied turn's owner | the `parent_references` fork row, else the first copied turn's owner |
| `sessions.subagents`, `workflows` | sidecar transcripts beside the file | one per `subagents/*.json` manifest; `workflows` is 0 |
| `sessions.abandoned` | messages on rewound branches | 0: steps are linear |
| `sessions.versions`, `turns.version` | `version` on each line | `[]` and NULL: `agy` writes its version to `cli.log`, not into a session |
| `turns.kind` | the reader's label, `interrupt` for the Esc marker | the reader's label, `interrupt` for a canceled planner step the export never got |
| `turns.interrupted` | 1 on the marker turn | 1 on a turn holding a step with status `CANCELED` (6) or a declined call |
| `turns.model`, `effort` | the first assistant line | the first planner line's `model`, split at its effort suffix |
| `turns.in_tok`, `out_tok`, `cache_read` | each API message once | the sum over the turn's planner lines; each step is one message |
| `turns.cache_write` | reported | NULL: not reported |
| `turns.skill` | `attributionSkill` | derived: see below |
| `prompts.source` | `promptSource`, `queued` for a queued attachment | `queued` for a prompt sent into the reply under way (metadata field 33), else `typed` for `source: USER_EXPLICIT`; NULL otherwise |
| `prompts.after_interrupt` | an interrupted turn stands between the reply and the prompt | the same rule |
| `calls.ts`, `duration_ms` | the call's line to its result's line | the result step's creation to its completion; the planner step's creation while there is no result |
| `calls.is_error` | the result's flag | step status `ERROR` (7), which the reader already reads |
| `calls.rejected` | the harness's sentence for a declined or interrupted call | step status `CANCELED`; status `ERROR` with `user denied permission to` in its text; a question whose every answer is `User Skipped` |
| `calls.meta` | scalar facts of the structured result | `isAsync` for a command that went on in the background (its export line says so, or a task notice names its step), `agentId` for the conversation an `invoke_subagent` created |
| `questions` | `AskUserQuestion` input and structured answers | `ask_question` input (`options` as bare strings, `is_multi_select`) and the result's `A<n>:` lines; all `User Skipped` is `rejected` |
| `replies.duration_ms` | the `turn_duration` lines | first creation to last completion of the steps sharing the trigger's `execution`; a prompt starts one, and so does a task or subagent notice |
| `events` | `turn_duration`, `stop_hook`, `hook`, `compaction`, `refusal`, `pr_link`, `plan_exit`, `edited_file` | `turn_duration` (one per execution), `compaction` (one per `CHECKPOINT`, with `preTokens` from the planner step before it and a NULL `trigger`) and `hook` (one per system step a hook injected, `source: SYSTEM_SDK`) |

Sessions' token totals include a checkpoint's own usage, as the transcript's stats bar does; no turn carries it.

Basis:

- Durations: step metadata field 1 is creation and field 8 completion, with a status history in field 26 (a tool result goes 1 → 2 → 3 or 7, a planner step 8 → 3). The 42 result steps took a median 7.1 s and at most 18.9 s; 39 of them belong to one session that called tools in large batches (32 calls in one reply), so the median is not that of a single call. One `run_command` (`agy --help`): created `.155`, running `.346`, done `2.68 s` later.
- Executions: every one of the 110 steps carries field 12. It groups them into 26 executions, each a contiguous run of step indices that starts at a `USER_INPUT` and holds no other. First creation to last completion: median 5.4 s, longest 257 s.
- Usage: 37 of 37 planner lines carry `input_tokens`, `cache_read_tokens` and `output_tokens`; `input_tokens` excludes the cached part (2,191 beside 11,096 cached), as Claude Code's does.
- Sources: 26 of 26 `USER_INPUT` lines are `USER_EXPLICIT`.
- Errors: the one failed call's result is `Encountered error in step execution: file does not exist`, which `signature` groups as it stands.
- Declines: a command declined at the permission prompt leaves its result step at status 7 (`ERROR`) with `permission check failed for unsandboxed "ls": user denied permission to run command:` and the command; the TUI calls it `Interrupted`. The `permissions` column is empty in every step: the request and the decision are in `step_payload` field 147. A reason typed with the decline (Tab on "No") is not stored on the step: it is the next `USER_INPUT`, so `stops` shows it as `typed_next` and leaves `reason` NULL.
- Esc: before any text there is no planner row at all, so nothing marks it. With partial text the planner step is status 6 and keeps the text in its payload; while a tool runs the result step is status 6. Neither reaches the export.
- Background work and subagents: a `run_command` past `WaitMsBeforeAsync` stays `RUNNING` in the export while its row settles to `DONE`; the export line reads `Tool is running as a background task with task id: <conversation>/task-<N>`, and the notice that ends it comes from that sender. A subagent's result is a `GENERIC` step naming the child (`Created the following subagent: { "conversationId": … }`), one manifest per child, and its report is a system step from the child's id. Each notice starts an execution with no `USER_INPUT`.
- Hooks: `agy` 1.5.16 reads hooks from `.agents/hooks.json`. `SessionStart` and `PreInvocation` injections are system steps with `source: SYSTEM_SDK` (step metadata field 3 = 6 in the database) and `The following system message was injected by a <event> hook:`; a `PreToolUse` deny is status 7 with `tool call denied by pre-tool hook: …`. `PostToolUse` and `Stop` leave nothing in the session.
- Queued prompts: a prompt typed while the agent works is delivered after the reply as a plain `USER_EXPLICIT` input; one sent into the reply (alt+m) carries metadata field 33 = 1.
- Checkpoints: `/compact` is a `USER_INPUT` (`/compact`), then a `CHECKPOINT` whose content is the summary, with its own usage (`input_tokens 2950, cache_read_tokens 8028, output_tokens 240`) and no model. No field names a trigger in plain text.
- Questions: `ask_question`'s input has no `header`: `questions[].{question, options, is_multi_select}`, with `(Recommended)` inside an option string. The result is `A1: Blue`, `A1: (Recommended) Apple, Plum` for several picks, `A1: a goldfish named Bob` for typed text, and `A1: User Skipped` (status 3) for a dismissal. That shape and `User Skipped` are what the app's question card parses (`askQuestion.ts`). `reader::tool::answers` in `core` reads them as the card's `parseAnswers` does, and both test suites read the same cases (`reader/ask_answers.json`), so the card and the rows cannot read an answer differently.

### Derived columns

**`op`.** One function in `core`, `reader::op(name)`, in place of `is_shell_tool`, `is_question_tool` and the file-operation match in `view.rs`:

| `op` | Claude Code | Antigravity CLI |
|---|---|---|
| `shell` | `Bash` | `run_command` |
| `read` | `Read` | `read_file`, `view_file` |
| `edit` | `Edit`, `MultiEdit`, `NotebookEdit` | `edit_file`, `replace_file_content`, `multi_replace_file_content` |
| `write` | `Write` | `write_file`, `write_to_file` |
| `ask` | `AskUserQuestion` | `ask_question` |
| `agent` | `Agent`, `Task` | `invoke_subagent` |

**`programs`, `program`.** Derived for every call whose `op` is `shell`, from the command line `input_text` already returns for both tools.

**`path`.** `reader::call_path(name, input)`: `file_path`, `notebook_path` or `path` for Claude Code; `Path`, `TargetFile` or `AbsolutePath` for Antigravity. `session files` uses the same function.

**`skill` for Antigravity.** A call with `op = 'read'` whose path ends `/skills/<name>/SKILL.md` attributes its turn, and every later turn of the same reply, to `<name>`. A later such read in the reply takes over from its own turn. It lapses at the next trigger, as `attributionSkill` does. It is a reading of intent: a session that opens a `SKILL.md` to inspect it is attributed too, and `sessions schema` says so.

**Content key for Antigravity.** `derive::content_key` over the first step's database creation time and the turn's kind, with no text and no call ids. A turn whose first step another conversation wrote is that conversation's turn, wherever the fork cut it: counts do not double. A boundary turn that went on with the fork's own steps after the cut is a copy too, so those steps count in the parent's turn's place; `agy` starts a fork's own work with a prompt, which opens a turn of its own. Without the database the export's time, cut to the second, is all there is, and the key hashes the text and call ids as Claude Code's does.

**`rejected`.** The fact when the extractor gives one, else `derive::rejected` on the text.

Basis: two of the real sessions read a `SKILL.md`. `99feb1af` read `…/builtin/skills/agy-customizations/SKILL.md` to answer a question about how `agy` loads rules, which is the skill at work. `f0abcd19` read `…/builtin/skills/antigravity_guide/SKILL.md` while researching `agy`'s files, which is the inspection case.

### Reports

| Report | Change |
|---|---|
| `tools` | `case when op = 'shell' then coalesce(program, tool) else tool end` |
| `silent` | `coalesce(program, tool)`; it reads `commands`, so it covers both |
| `rereads` | `op = 'read'` |
| `stops` | interrupts are turns with `interrupted = 1` and no rejected call in that turn or the one before; declined calls are unchanged. `reason` reads Claude Code's `the user said:`; an Antigravity reason is the next prompt, `typed_next` |
| `hooks` | also counts Antigravity's `PreToolUse` denials as blocks; its `hook` events count as runs |
| `compactions` | unchanged: an Antigravity row has a NULL `trigger` |
| the rest | unchanged |

`sessions schema` gains `provider`, `op` and `interrupted`, a line naming the columns and event types Antigravity leaves NULL, the `skill` rule, and `op = 'read'` in place of `tool = 'Read'` in its examples.

A `[[rule]]` in `checks.toml` fails on `tool =` or `tool in` followed by a quoted name in `crates/query/src/report.rs` and `scope.rs`; its message says to filter on `op`, which holds for both CLIs.

## Commands

- **Roots.** `sessions::run` takes `Roots`. It fails only when neither root is known.
- **`--provider claude|agy`.** On every command, with the other scope flags, and carried into the command a cut-off page prints.
- **Header.** `361 sessions (349 claude · 12 agy) · …` when the scope holds both, the plain count otherwise.
- **`list`.** A `provider` column after `sid`; `provider` in `--json`.
- **`find`, `prompts`, `pack`.** A session's header line names its provider after the sid (`══ 99feb1af · agy · zillydev · 11-25 → 11-25 · 9 prompts`). They open a session through `Doc::open` on the stored path, which dispatches on the provider, so hits, addresses and chunk plans are the reader's own.
- **`find --op <op>`.** On `sessions find` and `session find`: only calls of that kind, whichever tool made them. `--tool` stays a match on the native name.
- **`check`.** Unchanged: an address resolves through the same `Doc`.
- **`cache`.** Prints both roots and the session count per provider.

## The single-session reader

- **A checkpoint's summary is a `recap`.** It repeats earlier turns as a compaction's recap does, so `read` prints it as one line, `find` skips it and `show` prints it whole.
- **`chunks --json` carries `provider`.** `session-digest.js` tells its readers which CLI recorded the session, and its prompts say "a recorded coding-agent session".
- **`op` and `call_path`** replace the per-view tool matches, as above.

## Skill

`SKILL.md`: the `find` row teaches `--op shell` beside `--tool`, and the fourth case no longer sends Antigravity sessions back to one-at-a-time reading. `across-sessions.md`: the store holds both providers; `--provider` is in the scope list; a short table gives the columns Antigravity leaves NULL and the `skill` rule; the examples use `op`.

## Probes

Each is one session recorded with `agy` 1.5.16 under a separate home, on `gemini-3.8-flash-low`. What it showed is a Basis line above and a builder in `agy/testkit.rs` (`declined_result`, `hook_injection`, `notice`, `injected`).

| Probe | Session | What it decided |
|---|---|---|
| A tool call declined at the permission prompt, plain and with a reason | `d3fe7809` | status 7 and the `user denied permission to` text: `rejected`, and the turn interrupted; the reason is the next prompt |
| Esc while the model writes and while a tool runs | `43d3b48e` | status 6 for both, neither in the export; before any text, no step at all |
| `ask_question` by a pick, several picks, typed text, and skipped | `c7a085f5` | no `header`; `A<n>:` results; a skip is `User Skipped` at status 3 |
| `/compact` | `b1546dbf` | the `CHECKPOINT` holds the summary and its usage; nothing names a trigger |
| A subagent that reports back | `6e92fc03` | one manifest per child; the report is a notice that starts its own execution, a `task` turn |
| A `run_command` past `WaitMsBeforeAsync` | `67be83ed` | the export line names the background task; the row settles in place; the notice starts its own execution |
| `agy`'s own `/fork` | `811cdb5e` → `9d7bddba` | copied rows are byte-identical, metadata fields 1, 12 and 20 included; `brain/` paths are not rewritten; the fork's export holds only its own steps |
| Prompts typed while the agent works | `2e6da476` | a queued prompt is `USER_EXPLICIT`; one sent into the reply carries metadata field 33 |
| Hooks | `2c178cfa` | injections are `SYSTEM_SDK` system steps; a `PreToolUse` deny is status 7 |
| A permission prompt left waiting | `7cf9a538` | the status history holds status 9 for the wait (23.6 s here) |

## Testing

- **`ROWS_HASH` holds across the builder split.** Step 2 of the build order changes no stored row; the pinned hash proves it before the schema moves.
- **Twin fixtures.** One scripted conversation (prompts, a slash command, shell commands that pass and fail, a read, an edit, a question, an interrupt, a compaction, a task notice) is written once by the Claude kit and once by `agy::testkit`. The views agree on kinds, prompt text, reply shape, `op`, `is_error`, `rejected`, `program`, `path`, `interrupted`, `after_interrupt` and the question rows. The columns allowed to differ are listed in the test: `tool`, `input`, ids, `cache_write`, `version`, `skill`, `meta`.
- **Every report on an Antigravity-only fixture** returns the rows its Claude twin does, apart from `hooks`.
- **Copies:** a fork made by `agy::fork::fork` itself, cut at a reply's end and cut inside a reply; a fork whose prose names its own `brain/` path; two sessions holding the same notice in the same second. Counts do not double, and every turn whose steps all have another conversation as `origin` is a copy.
- **Sync property test** gains Antigravity operations: steps appended through the WAL, a new session, a deletion, a fork, a retitle by annotation, a retitle in `conversation_summaries.db`, a background command settling in place. Syncing gives the rows a rebuild gives.
- **Scope property test** gains `--provider` and a mixed corpus.
- **Discovery:** a Desktop App import, a subagent conversation and a session with no steps are not rows; the subagent is in its parent's count.
- **Short ids** are unique across providers, and `--session` finds either.
- **`sql`** on a mixed corpus: `commands` holds both tools; `group by provider` splits them.
- **A store named by the Claude root alone** is removed on open.
- **A session that fails to load** (a truncated `.db`) keeps an `error` row and the rest load.

`agy::testkit` is behind a `testkit` feature of `core`, which `crates/query` enables as a dev-dependency. It writes step metadata with nanosecond times, an execution id and an origin.

## Known cost

| What | Measured |
|---|---|
| Open and render all 12 Antigravity sessions (`session info` on each, one process per session) | 0.15 s |
| Extra stats per command | 4 per Antigravity session, and one read of `conversation_summaries.db` |
| A first run on an existing store | a full rebuild: 3.1 s for 1,377 sessions (1,365 Claude Code, 12 Antigravity), 402 MB |
| A command with nothing changed | 0.05 s (`sessions list --provider agy`) |

Measured 2026-11-25 with the release build on an Apple M5 Pro. An Antigravity session costs a SQLite open and a JSONL parse; nothing here is large enough to show what a long one costs, and the first probe that checkpoints gives that number.

## Build order

1. **Probes.** The table above, recorded and written into this spec and the test kit.
2. **Split the builder.** `Facts`, `facts::claude`, `rows::build(doc, facts)`. `ROWS_HASH` does not move.
3. **`core`.** `reader::op` and `call_path`; `agy::cli_sessions`; `Reading` with the turn-to-steps map; `execution` and `origin` on `DbStep`; the answer parser; the `testkit` feature; a checkpoint's summary as a `recap`.
4. **Store v2.** `provider`, `sig`, both roots, `facts::agy`, the old store's removal. `Sessions::open` and the CLI take `Roots`. `list`, `sql`, `find`, `prompts`, `pack` and `check` answer over both.
5. **Views, reports, flags.** `op`, `interrupted`, `provider` in every view; the report changes; `--provider`, `--op`; the header and the `list` column; the check.
6. **Skill and docs.** `SKILL.md`, `across-sessions.md`, `session-digest.js`, `sessions schema`, FEATURES, README, CHANGELOG, and the "Claude Code sessions only" decision and its "Later" entry in `2026-11-24-cross-session-queries-design.md`.

Each step ends with `make test`. Nothing here is shown in the app's UI, so there is no proof to add and no guided handoff; the `ccm` on PATH is refreshed with `cargo install --path crates/cli`.

## Later

- **Subagent conversations.** An Antigravity subagent is an ordinary conversation (`conversations/<child>.db`) that its parent's manifest names, so it can be read with what exists: `session info` naming the children so each can be read by id, and the store loading them as sessions with a `spawned_by`, which is not `forked_from`. Claude Code's subagent and workflow transcripts are the same item in `2026-11-24-cross-session-queries-design.md` and need the reader's planned `agent:<id>` address.
- **Desktop App conversations** (`~/.gemini/antigravity`), which discovery leaves out.
- **Approval waits.** The status history (metadata field 26) holds status 9 while a call waits for approval or an answer, so `calls.duration_ms` can be split into the wait and the run.
- **A fork `agy` made itself.** Its export holds only the steps after the cut, so the reader, and with it the transcript and the store, shows only those; the copied history is in its database alone. Reading database-only `DONE` steps would show it, and the content key already recognises those turns as the parent's.
