# Session reader trees: subagents, workflows and swarms

## Problem

`ccm session` reads one top-level transcript. More bytes live beside it than in it (measured 2026-12-04: `7.45 GB` of child artifacts against `5.98 GB` of top-level Claude transcripts), and none of it can be opened:

- **Claude subagents and teammates.** `<sid>/subagents/agent-a<id>.jsonl` + `.meta.json`. `open_session` rejects a non-UUID stem, and `resolve_session` never looks below `<project>/`.
- **Claude workflows.** `<sid>/workflows/wf_<id>.json` holds the run (phases, logs, uncut `result`, `workflowProgress[]` with ~400-char `promptPreview`/`resultPreview`). `<sid>/subagents/workflows/wf_<id>/journal.jsonl` holds each agent's uncut structured result and `agent-<agentId>.jsonl` its uncut prompt and inner calls.
- **Agy subagents and `/swarm`.** Workers are hidden `conversations/<uuid>.db`s linked from `brain/<parent>/.system_generated/subagents/*.json`. A swarm's roster, plan and coordination log live in `.system_generated/swarm/{swarm.json,members.json,plan.json,board.jsonl}`. The coordinator transcript is flooded with board wakeups (`0a572bd7`: 26 of 48 turns), and a worker opens as `(untitled) · 0 prompts`.

`info` ends at `not read 100 subagent transcripts · 7 workflow runs`. Layouts: KB `agents/claude-code-workflow-and-subagent-files.md`, `agents/agy-swarm-and-subagent-files.md`, `agents/claude-code-agent-teams.md`.

## Non-goals

- Indexing child turns and calls in `ccm sessions` (`s_turns`/`s_calls` stay top-level). Child turns are read on demand by `ccm session … <addr>` and `--tree`.
- Agy `run_workflow` runs as workflow documents: their child conversations open as `subagent`s.
- App UI, `~/.claude/teams/` runtime dirs, and editing, forking or deleting children.

## Addressing

`<s>` is any of:

- `<parent>/<child>`, where `<parent>` is a top-level session (id, prefix or path) and `<child>` is a workflow id or prefix (`wf_c9ba42b7`), an agent id or prefix (`a6563289`), a roster, teammate or subagent `name` (`stage2-integrator`, `companion-latest-main`), an Agy child uuid prefix, or `board`. A child is `<sid>/<id>` at any depth; a later part (`<sid>/<agent>/<child>`, `<sid>/<run>/<agent>`) is looked up among the children the part before it started.
- An id or prefix, or a file path (relative or absolute: `agent-*.jsonl`, `wf_*.json`, `board.jsonl`, a child `.db`). A prefix any top-level session's id starts with names sessions only; Claude children (`wf_c9ba42b7`, `a6563289`) are searched when none does. A child named directly is reported under its scoped address.

Every handle is unique in its family and opens exactly that child. An agent whose agentId is not hex (`aremind-me-what-ff22…`) takes its meta `name` when no other child has it; a prefix handle never ends in `-`. A name two children share takes `~` and the shortest id prefix (4 or more characters) that tells them apart (`x~ateam-x-1`); a workflow agent whose agentId another child also has is addressed through its run (`86e01b56/wf_063dd8df/a857d7d8`), its twin keeps the plain handle. A fork's address for an inherited worker opens it as its owner's child, as its id does. An ambiguous selector lists every candidate's scoped address. Continuation hints print the scoped address.

A Claude session dir whose transcript is gone (`<sid>/` holding `subagents/` or `workflows/`, no `<sid>.jsonl`) is still a parent: `<sid>/<child>` and a child's bare id open, `tree <sid>` lists its children under the title `(transcript missing)`, and any other command on `<sid>` fails with `<sid>: transcript missing; its dir holds 1 subagent → ccm session tree <sid>`.

## Document kinds

Every opened document has a `kind` (printed by `info`, `info --json` → `"kind"`):

| kind | source | metadata in `info` |
|---|---|---|
| `session` | top-level transcript | `children` summary |
| `subagent` | Claude `agent-*.jsonl` (`agentType` not `workflow-subagent`, no `taskKind`); Agy `invoke_subagent` child | parent, spawning `#n.k`, `agentType`/role, description, `parentAgentId`, `spawnDepth`, `worktreePath`, `isFork`, `forkedSkill` |
| `teammate` | Claude meta `taskKind: "in_process_teammate"` | parent, `name`, `teamName`, `color`, `spawnedAgentType` |
| `workflow_agent` | Claude `subagents/workflows/wf_<id>/agent-*.jsonl` | workflow, phase, label, `#p.k` in the workflow |
| `swarm_worker` | Agy manifest `typeName: "worker"` / `members.json` roster | `swarm_id`, roster name, `role`, `model`, `workspace_mode`, `phase`, `last_read_seq`, `killed` |
| `workflow` | `wf_<id>.json` (+ journal + agent files), else its agents' dir | `workflowName`, `status`, `durationMs`, `defaultModel`, `agentCount`, `totalTokens`, `totalToolCalls`, phases, `sections` (`--json` also `scriptPath`) |
| `swarm_board` | `swarm/` dir | `swarm_id`, `created_at`, title, `plan.json` goal/threads/tasks, `members.json` roster |

A child with no prompt title takes its roster `name`, then `role`, then `description`. A workflow agent takes its run `label` and a fork (meta `isFork`, or `agentType: fork`) its `description` even with a prompt: their first prompt is the harness's frame.

## Child documents

**Workflow (`<sid>/wf_…`).** Turn `#p` is `phases[p-1]` (kind `phase`, text `title — detail · N agents`). Call `p.k` is the k-th `workflow_agent` of that phase by `index` (tool name `workflow_agent`): input is the agent's uncut first prompt from `agent-<agentId>.jsonl`, result its uncut journal `result` as JSON, an error when `state` is failed. A missing transcript or journal result falls back to the run record's ~400-char preview, opened by a `(preview: …; transcript missing)` or `(preview: …; journal has no result)` line; a `find` hit in one reads `call (preview)` or `result (preview)`. An item queued but never started has no agentId: it is still a call (label, state, preview prompt), so each phase counts every agent the record lists, but no child. The call line reads `▸1 workflow_agent: review:topup-logic [a6563289 · claude-opus-5-5 · 25 calls · 240s] → ~1.4K tok [→ da50b299/a6563289]`; the mark, also on `show`'s header, names the scoped address of an agent whose transcript is on disk. `script`, `args`, `logs`, `result` and `error` are named sections, not turns: `read` opens with a header (name, status, phases, agents, tokens, summary, section sizes) when it starts at the first phase, and ends with the result's head (else the error's) on the page that reaches the end; both count against `--budget`, and a head that does not fit leaves `show <wf> result` as the page's last line. `show <wf> script|args|logs|result|error` prints one whole. `script` is the inline `script` field (a `scriptPath` can name another project dir). A run with no record (stopped, or still running) is its agents' dir `subagents/workflows/wf_<id>/`, read as status `no run record` with phases in the order its agents first started in them (the journal's `started` `phase`, else each agent meta's `workflowPhase`) and agents in start order, then the files the journal does not name; `tree`, addresses and the `workflows` view list it like any run, its model, calls and tokens (input + output + cache write) and each agent's model, state, calls and tokens taken from the agents' child stats. `show <wf> script` (or any section) says it has no run record, so no sections.

**Swarm board (`<sid>/board`).** Turn `#n` is `board.jsonl` `seq` n, kind `brief` (`"kind": "brief"`) or `post`. The id is the `request_id` prefix, the time the line's `time` (local), the text `<agent>: <text>`. `read` and `outline` of an inherited board (below) from its first post open with a `note` line naming the owner and `ccm session read <owner>/board`; `info` prints a `copy` line.

**Child conversations** open through the normal Claude or Agy readers; nothing about their turns changes.

## Parent views

- **`info`** prints `kind` and, for a session with children, `children 7 workflows (99 agents) · 1 subagent → ccm session tree da50b299`, in place of the `not read` counts (abandoned branches keep their line). `--json` adds `kind`, a child's `origin {addr, parent, spawn, meta}` (`meta` is the kind's metadata) and `children {subagents, teammates, workflows, workflow_agents, swarm_workers, board_posts}`.
- **`tree <s> [--json]`** lists the document's children: workflows (with agents per phase, status, tokens, duration), the swarm (goal, board size, members with state and model), teammates, and subagents nested under their `parentAgentId`. Each row carries the spawning call `#n.k` in its parent (a slash-command forked skill's `#n`), the scoped address, kind, and the child's stats (below): model, state, turns, calls, failed. A child's whole document is read only when it started children of its own, to link them. A run's line sums its record; `tree <sid>/wf_…` lists its agents, each with the model and calls of its child stats when it has a transcript (else the record's), a queued one with no agentId with `-` for its address. `--json` writes `null` for every absent `addr`, `id` or `spawn`.
- **Spawning calls** (`Agent`, `Task`, `Workflow`, `invoke_subagent`, swarm `add`, a `Skill` call that forked) end their call line with `[→ <addr> · <stats>]` in `read` and `show`. Links come from the result text (`agentId:`/`agent_id:`, `Run ID: wf_…`, `"conversationId"`, swarm `add`'s `conversation_id`), then from a meta `toolUseId`. A skill the `Skill` tool forked into an agent is linked to that call by its result line's `toolUseResult` (`status: "forked"`, `agentId`); one a slash command forked has no call: its spawn is `#n`, the command turn its `system/local_command` `<forked-skill-launch>{"agentId":…}` line answers. Both are read from the parent's raw lines, only while a subagent or teammate is still unlinked.
- **Board wakeups.** In an Agy coordinator's `outline` and `read` (except `--detail full`), a maximal run of turns that starts with a `[swarm] new board message #N` system turn and holds only such notices, `[board] the latest message is #N` notices, and assistant turns with no text whose calls all read, post or wait on the board (`message` ops, `swarm_wait`) or read the swarm (`swarm` `status`, `list`, `members`, `read`, `board`) and carry no spawn mark, prints as one line (a turn that adds, kills or retitles a worker ends the run and prints with its mark): `#15–#40 board · 9 wakeups (seq #10–#18) · ccm session read 0a572bd7/board --from 10 --to 18`. Ordinals never change; `show` prints the literal turns.
- **`--tree` on `find`, `files` and `commands`** runs over the document and every non-inherited descendant (children, workflow runs, workflow agents, the board), prefixing each hit `[<addr> <kind> #<turn>]` (`[da50b299 session #5.3]`, `[da50b299/a562a05c workflow_agent #3.3]`). A range applies to the root document only.

`--op agent` also matches a workflow's `workflow_agent` calls, and `--op` gains `workflow` (`Workflow`, `run_workflow`), `swarm` (`swarm`, `swarm_wait`, `manage_subagents`) and `message` (`SendMessage`, `send_message`, `post_message`, `read_board`).

## Cross-session (`ccm sessions`)

New store tables, filled when a top-level session syncs, exposed as views with `sid` and a scoped `addr`:

- `children`: `addr, child, kind, parent, workflow, call_at, name, role, model, state, turns, calls, failed, in_tok, out_tok, cache_write, cache_read, duration_ms`, where `child` is the unique handle. One slim pass per child file; no turn text is stored. Every agent with an agentId is a row, whether or not its run record lists it; a queued one with none is not.
- `workflows`: `addr, call_at, name, status, summary, model, phases, agents, calls, tokens, duration_ms, error, result_head`, one per run, a run with no record as status `no run record` with `model`, `calls` and `tokens` summed from its agents' stats. `agents` is the record's `agentCount` (its agent files when it has no record), so a queued agent counts and an agent file the record leaves out does not.
- `call_at` is the session's spawning call `#n.k` (`ccm session show <sid> n.k`), a slash-command forked skill's launching turn `#n`, or a workflow agent's own `#p.k` in its run; it is empty when no call in the session names the child, as for one another agent spawned.
- `swarms`: `addr, swarm_id, title, goal, members, posts, inherited`; `board`: `addr, at, seq, ts, kind, agent, mentions, text`, where `at` is `<sid>/board <seq>` (inherited boards are not copied).
- `ccm sessions check` reads a child's or board's address (`0a572bd7/board 21`, `da50b299/a6563289 #1`) through the reader's resolver; a session's from the store.
- `sessions` gains `child_calls, child_failed, child_in_tok, child_out_tok, swarms`; the scope header's children line names the views and `ccm session find <s> <regex> --tree`.

**Child stats** are one function (`reader/stats.rs`) that `tree` and the `children` view both call, so they agree for every child. A Claude child's come from a streaming scan of its lines (usage counted once per message id, at the most any of its lines reports, since a message's first lines can carry a streaming reply's partial usage); an Agy child's counts from its own reader, its tokens from the store's step facts. `turns` counts prompts (typed, or the message that hands an agent its task) and replies, a reply running through background-task notices, so it is not the document's turn count `info` prints. `model` is what the transcript ran, else the meta's alias; `state` the run record's or roster's, else `done`/`unfinished` as the transcript's last line ends a reply or not. `failed` counts as `sessions.failed` does: an errored result the user declined or interrupted (`stats::rejected`; agy's permission denial, a canceled step or a skipped question, `stats::agy_rejected`) is no failure. A workflow agent with no transcript keeps its run record's calls and duration. One agentId can name two transcripts (a workflow agent a background subagent went on with); each is a row with its own `addr` and `call_at`.

A session's signature folds in its child files (Claude `<sid>/subagents/**`, `<sid>/workflows/*.json`; Agy manifests and `swarm/` files), so a finished workflow re-syncs its parent. `Store::VERSION` goes to 4.

## State and invariants

- **One family index.** `reader/family.rs` walks a parent's child files once and answers addressing, `info`'s summary, `tree`, `--tree`, spawn links and the query tables. A bare id's search across sessions (`address.rs`) only finds candidate files; each opens through its parent's family.
- **Inherited swarms.** A `swarm/` dir whose `swarm_id` is not the conversation's own id was copied by a fork: `tree` marks it `inherited from <id>`, and `--tree` and the query tables skip its board and workers. The original coordinator owns them (`29885e43` owns; forks `a9d23263`, `6085ac37` inherit).
- **Children are never sessions.** Discovery, `ccm sessions list` and `s_sessions` stay top-level only, so a session dir with no transcript has no row.
- **Lossless workflows.** Every `workflowProgress` agent is a call; full prompt and full result come from the agent file and journal whenever they exist.
- **Stable addresses.** Board `#n` = `seq` n; workflow `#p` = phase p; collapsing is display-only.
- **Decoupled.** All of it lives in `crates/core` (`session/reader/`), `crates/query` and `crates/cli`; nothing in `crates/app` changes.

## Verification

- Unit tests on fixtures: each kind's metadata and title fallback; workflow phase/call mapping, uncut journal results, preview fallback, sections; board ordinals and kinds; collapse runs and the `--detail full` bypass; address resolution (scoped, direct prefix, path, ambiguous); inherited swarms; spawn links; `--tree` tags; new ops; query tables, views and rollups (`ROWS_HASH`), a declined call left out of a child's `failed`, and each `call_at` opening with `show`.
- `make test`; `file_size_test.sh` with the `view.rs` ceiling lowered as code moves out (`reader/mod.rs` is under the cap).
- Read-only against real data with a scratch `CLAUDE_CODE_MANAGER_CACHE_DIR`: `da50b299` (`tree`, `/wf_c9ba42b7`, `show wf_c9ba42b7 1.1|script|result`, `/a6563289`, `find … 'TopUpTimeout' --tree`), `4493c77f/companion-latest-main`, `0a572bd7` (`tree`, collapsed `outline`, `/board`, `/stage2-integrator`, `commands --tree --failed`), `29885e43` vs `a9d23263`/`6085ac37`, `5b1e578b`, and `ccm sessions sql` over the new views.
