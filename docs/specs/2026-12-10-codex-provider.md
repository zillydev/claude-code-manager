# Codex as a third provider in the Rune client

Design pinned with the user, 2026-12-10. Evidence: `codex-cli` 0.175.0 (`codex app-server generate-json-schema --experimental`, and fork, archive and delete probed over stdio in a throwaway `CODEX_HOME` holding one copied rollout and no `auth.json`), `~/.codex/models_cache.json`, and headless renders of the model panel at 1280×800, 820×560 and 640×420. Pinned pictures: `screenshots/codex-provider/target-panel-640x420.png`, `target-panel-820x560.png`, `target-identity-sheet.png`. Reading rollouts is `2026-12-07-codex-session-reader-design`; the wire contract is the KB's `agents/codex-app-server-protocol.md`.

Out of scope: `approvalPolicy` `untrusted` and `granular`, `sandbox` `read-only`, an unarchive action, Codex's realtime, goals, memory and attachment methods, MCP elicitation other than a tool call's approval, the execpolicy amendment.

## 1. Identity

- `Provider::Codex`: `as_str` `codex`, `who` `Codex`; keys and start picks use `#codex`.
- **Mark:** `glyphs::CODEX`, Codex's mark (a rounded blob with `>_` cut out; Lobe Icons, MIT) through `mark!`, said as `codex` to assistive tools.
- **Colour:** none of its own. Like the other two marks it takes the tone around it: the accent on a sidebar row, the session header and a set provider filter, muted in the chip and the panel's footer, the accent on a chosen tab.
- **Provider filter:** a `Codex` row; the layers glyph stands for every provider.
- **Order** wherever providers are listed: Claude, Antigravity, Codex.

## 2. Start screen and model panel

```
┌──────────────────────────────────────────────────────────────────┐
│  ✳ Claude    ◆ Antigravity   [ ⬬ Codex ]                    Tab  │
├──────────────────────────────────────────────────────────────────┤
│ ✓ 1  GPT-6.3-Astra   Our most capable and intuitive model.       │
│   2  GPT-6.2-Sol     Fast, go-to model for coding and everyday…  │
│      More models (4)                                             │
├──────────────────────────────────────────────────────────────────┤
│ ○ low  [◐ medium]  ● high  ◉ xhigh  ◈ max  ❖ ultra  ∞ persistent │
├──────────────────────────────────────────────────────────────────┤
│ New sessions: ⬬ GPT-6.3-Astra · medium       Save as default ⌘↵  │
└──────────────────────────────────────────────────────────────────┘
```

- **Tabs:** three chips, as the two are drawn; Tab goes to the next tab and ⇧Tab to the one before, wrapping. All three always show; a tab whose CLI lists nothing says so (`no_models_line`).
- **Rows:** `model/list`'s entries with `hidden` false, in the CLI's order: `displayName`, `description`, `supportedReasoningEfforts` as the row's efforts. Nothing collapses and nothing resolves (`resolved: None`). A session that ran on a model the list leaves out names it by its id.
- **Effort** follows `low, medium, high, xhigh, max, ultra, persistent` in ascending order. Switching models keeps the highest supported effort at or below the pick. Unrecognized efforts keep their CLI order and draw no glyph. Claude accepts only its own five levels.
- **Default level** comes from `defaultReasoningEffort` in `ModelChoice.default_effort`. The strip, chip and footer show it until a pick. Codex picks store the listed model with the effort so a different configured thread model cannot take that level. The most recently edited tab reopens with an unsent draft. Sending spends the folder's tab picks.
- **Width** reserves the strip for buttons alone in a narrow panel or with more than six levels. Whole buttons wrap as needed. The 640×420 case at 16 pt checks the bounds of every button.
- No ultracode row and no mode. `SetModel` and `SetEffort` reach a running host as the next `turn/start`'s `model` and `effort`.

## 3. Settings → Sessions

```
Codex
Auto-approve tool permissions                              [✓]
Terminal sandbox                                           [ ]
Codex runs commands without asking (approvalPolicy never) and with full disk and network access (sandbox danger-full-access). Applies to sessions started after the change.
Binary                                  [ codex on the login PATH ]
Runs /opt/homebrew/bin/codex                                Reset
```

- `sessions.codex`: `autoApprove` (default true), `sandbox` (default false), `binaryPath` (empty finds `codex` on the login PATH). The controls, labels and the resolved line are Antigravity's, shared rather than copied.
- Sent on `thread/start` and `thread/resume` as `approvalPolicy` (`never` with auto-approve, else `on-request`) and `sandbox` (`workspace-write` with the sandbox, else `danger-full-access`), with `approvalsReviewer: "user"`. The hint says what the current pair does: `on-request` asks before commands that need approval, `workspace-write` writes only inside the session's folder.
- With `autoApprove` off, `item/commandExecution/requestApproval`, `item/fileChange/requestApproval` and `mcpServer/elicitation/request` with `_meta.codex_approval_kind: "mcp_tool_call"` are the permission card. It offers the decisions the request lists, in its order: `accept` is Allow, `acceptForSession` Allow for this session, `decline` Deny; with no `decline` listed it ends on `cancel` as Deny and stop. A command approval lists `accept`, `{acceptWithExecpolicyAmendment}` and `cancel`; a file change lists none and gets all three; an MCP approval is Allow or Deny, answered `{action, content: null}`. Under `never` an MCP call fails instead of asking.
- `item/tool/requestUserInput` is the question card; dismissed, it answers `{answers: {}}` and the turn goes on. Stop answers every open card (`cancel`, empty answers) before `turn/interrupt`.

## 4. Fork, delete, lineage, Details

| Action | Call | Observed on 0.175.0 |
|---|---|---|
| Fork after a reply | `thread/fork {threadId, lastTurnId, excludeTurns: true}` | a new rollout whose `session_meta` has `forked_from_id` and `history_base` |
| Delete | `thread/archive {threadId}` | the rollout moves to `archived_sessions/`; `thread/unarchive` moves it back |
| Delete a session that has forks | `thread/archive` | succeeds; a fork still resumes and lists the parent's turns |
| Delete a thread another process has loaded | `thread/archive` | refused `-32600 "thread <id> already has an active writer"`, even while idle |
| (not used) `thread/delete` | | removes the file for good; refused while a fork references the thread |

- **Native only.** The client never writes a rollout or one of Codex's SQLite files. Fork and archive are each a one-shot `codex app-server` (`initialize`, the call, stdin closed) needing no sign-in. A fork works while another process has the thread loaded. Delete closes an idle host of ours first and refuses a busy one, so the archive's process is the thread's only writer; a thread another process holds (a terminal, another app) stays, with `Codex is running this session somewhere else (a terminal or another app); quit it there, then delete again.`
- **Fork point:** offered on the reply ending a Codex turn that completed or was stopped, and it keeps that turn. A running turn's rows offer none. The new session is rekeyed to the id Codex mints.
- **Fork's transcript:** the parent's turns up to `history_base.end_ordinal_exclusive`, read from the parent's rollout (in `sessions/` or `archived_sessions/`), above the marker `forked from here · above is from <parent>`. With no parent file the marker reads `forked from <id> · earlier turns are not on disk`. Tokens, turns and calls count the fork's own lines.
- **Delete's confirm:** `Codex sessions move to Codex's archive, where you can restore them.`; the button reads `Delete`. The store lists `sessions/` only, so an archived session leaves the sidebar. A send to a listed session whose rollout has left `sessions/` (archived or deleted while its window stayed open) starts no thread: it is refused with `This Codex session was archived or deleted; it can't be continued here.` and its text goes back to the box.
- **Spawned agents** (`thread_source` `subagent`) are children of their parent, opened from the `spawn_agent` call, never sidebar rows.
- **Details:** provider, id, rollout path, folder and branch, CLI version, model and effort, tokens (input, cache read, output; cache write a measured 0), forked from; the copyable command is `codex resume <id>`.

## 5. Mid-turn sends

`Capabilities::codex()`: `writes_mid_turn` true. The keys are Claude's.

| While a turn runs | Call | Then |
|---|---|---|
| Enter | `thread/queue/add {threadId, clientUserMessageId, input}` | a tray row; Codex starts it as a new turn when the running one completes (`thread/queue/changed`) |
| take a row back | `thread/queue/delete` | `deleted: true`: the prompt returns to the box; `false`: the row already drained, so its turn took it |
| ⌃Enter | `turn/steer {threadId, expectedTurnId, input}` | the prompt joins the running turn; rows already queued are taken off the queue and steered ahead of it, oldest first; with no turn running, `thread/queue/start` |
| Stop | `turn/interrupt {threadId, turnId}` | settled on `turn/completed` with `interrupted`; Codex pauses its queue on an interrupt, so the driver then sends `thread/queue/start` and the queue runs next, as Claude's does |

Codex keeps its queue across processes and does not start it on resume. The driver deletes its own rows before its CLI ends, and a resumed thread deletes only the rows whose `clientUserMessageId` this client gave back to the box (`DriverSpec.returned`); another client's rows stay and drain after the next turn.

```
Idle ──Enter──▶ turn/start ──▶ Running
Running ──Enter──▶ Queued(n+1)            Running ──⌃Enter──▶ Steered (same turn)
Running ──turn/completed──▶ Idle, or Running on the queue's next prompt
Running ──Stop──▶ interrupted ──thread/queue/start──▶ Idle, or Running on the queue's next prompt
Steer refused, activeTurnNotSteerable ──▶ Queued     Steer refused, stale turn id ──▶ turn/start
No thread/queue/* on this CLI ──▶ Held in the client, sent at turn/completed
```

Invariant (the queue machine's, with a Codex case in its property test): a prompt is answered or returned to the box exactly once.

## 6. Phases

**Phase 1, read-only; no `codex` process is spawned.**

- `Provider::Codex` through `ccm-domain`, `ccm-core` and `ccm-ui`; the mark; the filter row.
- Sidebar rows, transcripts (commands, patches, image views, web searches, reasoning summaries, a fork's parent turns), Details and find from `crates/core`'s Codex store.
- A session another process runs shows Running while its rollout's unfinished turn is fresh, and its completed items appear as they are flushed.
- Codex rows offer no fork and are left out of Delete with `Codex sessions cannot be deleted here yet`; the start screen has two tabs and Settings no Codex block.

**Phase 2, `codex app-server`, in this order.**

1. `sessions.codex`, the Settings block, the resolved binary and `model/list`: the third tab, the panel, the chip, the footer and ⌘↵.
2. Fork and delete as one-shot calls.
3. The driver: `thread/start` and `thread/resume`, `turn/start`, [streamed tool results](2026-12-12-codex-tool-results.md) and other items retired one by one as the rollout carries each `item.id`, `turn/interrupt`, the permission and question cards, token usage, one failure per failed turn.
4. Queue and steer.

**Verified live on 0.175.0 before the step relying on each:** `turn/start` takes `effort: "ultra"` and the rollout's `turn_context` records it; archiving a thread another process has loaded is refused, while archiving through the owner (which hears `thread/archived`) or after it exits succeeds; the queue does not drain after an interrupt; `thread/queue/start` starts the named (else oldest) row as a new turn on an idle thread and is refused `thread already has an active or pending turn` while one runs.

## 7. Proof

- **L1:** `EFFORTS` and its glyphs (`○◐●◉◈❖∞`), `fit` across models with five to seven levels, the default level shown with no pick, Tab and ⇧Tab over three tabs, the queue machine's Codex cases and property.
- **L2 (offline):** Codex rows filter, open and find; a fork's transcript holds its parent's turns once; Delete archives a Codex row, and a thread held elsewhere stays with words saying so; the first send sends `SetProvider { Codex }`; recorded `app-server` sessions (`codex-wire/`, played by `ccm-replay`) play turns, a failure, an interrupt, approvals, a question, a queued prompt, a withdraw and a steer, and each live item hands over to its rollout row by id.
- **L3 (pictures):** `chat-start-codex-tab` at every size, `chat-model-codex-narrow` (seven levels, 16 pt, 640×420), `chat-model-codex`, `settings-sessions` with the Codex block, a sidebar with the three marks, `delete-confirm-codex`, a fork's marker.
- **Live (`make test-client-live`, a sandbox `CODEX_HOME` signed in by a copy of the access token alone):** a new session through `SetProvider`, the models listed before the first send, the selected model at `ultra` and `persistent` confirmed in the stream and on disk (GPT-6.3-Astra on 0.177.1), an approval answered, prompts steered and one queued and drained, a fork and an archive; the runner prints `codex --version`.
