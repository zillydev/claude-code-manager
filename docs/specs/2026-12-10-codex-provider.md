# Codex as a third provider in the Rune client

Design pinned with the user, 2026-12-10. Evidence: `codex-cli` 0.175.0 (`codex app-server generate-json-schema --experimental`, and fork, archive and delete probed over stdio in a throwaway `CODEX_HOME` holding one copied rollout and no `auth.json`), `~/.codex/models_cache.json`, and headless renders of the model panel at 1280×800, 820×560 and 640×420. Pinned pictures: `screenshots/codex-provider/target-panel-640x420.png`, `target-panel-820x560.png`, `target-identity-sheet.png`. Reading rollouts is `2026-12-07-codex-session-reader-design`; the wire contract is the KB's `agents/codex-app-server-protocol.md`.

Out of scope: `approvalPolicy` `untrusted` and `granular`, `sandbox` `read-only`, an unarchive action, Codex's realtime, goals, memory and attachment methods, MCP elicitation.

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
│ ✓ 1  GPT-6.2-Sol     Fast, go-to model for coding and everyday…  │
│   2  GPT-6.2-Astra   Our most capable model for complex coding…  │
│      More models (4)                                             │
├──────────────────────────────────────────────────────────────────┤
│ Effort   [○ low]  ◐ medium  ● high  ◉ xhigh  ◈ max  ❖ ultra  ← → │
├──────────────────────────────────────────────────────────────────┤
│ New sessions: ⬬ GPT-6.2-Sol · low            Save as default ⌘↵  │
└──────────────────────────────────────────────────────────────────┘
```

- **Tabs:** three chips, as the two are drawn; Tab goes to the next tab and ⇧Tab to the one before, wrapping. All three always show; a tab whose CLI lists nothing says so (`no_models_line`).
- **Rows:** `model/list`'s entries with `hidden` false, in the CLI's order: `displayName`, `description`, `supportedReasoningEfforts` as the row's efforts. Nothing collapses and nothing resolves (`resolved: None`). A session that ran on a model the list leaves out names it by its id.
- **Effort:** `EFFORTS` is `low, medium, high, xhigh, max, ultra`; `ultra` draws `❖`. A level outside `EFFORTS` keeps the CLI's place and draws no glyph. Claude's own accepted levels are a separate list of five (`claude::wire`), so `ultra` is never sent to it.
- **Default level:** `ModelChoice.default_effort` (`#[serde(default)]`) holds `defaultReasoningEffort`. With no pick, the strip shows that level chosen and the chip and footer name it.
- **Width:** the strip stays one line. Six levels fit in the narrowest panel (the 640×420 window, whose main pane is `MAIN_MIN_W`) at 13 pt and 16 pt; `model_narrow` asserts the last level, not `max`, lies inside the panel.
- No ultracode row and no mode. `SetModel` and `SetEffort` reach a running host as the next `turn/start`'s `model` and `effort`.

## 3. Settings → Sessions

```
Codex
Auto-approve tool permissions                              [✓]
Terminal sandbox                                           [ ]
approvalPolicy never (else on-request) and sandbox workspace-write (else danger-full-access). Applies to sessions started after the change.
Binary                                  [ codex on the login PATH ]
Runs /opt/homebrew/bin/codex                                Reset
```

- `sessions.codex`: `autoApprove` (default true), `sandbox` (default false), `binaryPath` (empty finds `codex` on the login PATH). The controls, labels and the resolved line are Antigravity's, shared rather than copied.
- Sent on `thread/start` and `thread/resume` as `approvalPolicy` and `sandbox`, with `approvalsReviewer: "user"`.
- With `autoApprove` off, `item/commandExecution/requestApproval` and `item/fileChange/requestApproval` are the permission card: allow once is `accept`, allow for the session `acceptForSession`, deny `decline`; Stop answers `cancel`.
- `item/tool/requestUserInput` is the question card.

## 4. Fork, delete, lineage, Details

| Action | Call | Observed on 0.175.0 |
|---|---|---|
| Fork after a reply | `thread/fork {threadId, lastTurnId, excludeTurns: true}` | a new rollout whose `session_meta` has `forked_from_id` and `history_base` |
| Delete | `thread/archive {threadId}` | the rollout moves to `archived_sessions/`; `thread/unarchive` moves it back |
| Delete a session that has forks | `thread/archive` | succeeds; a fork still resumes and lists the parent's turns |
| (not used) `thread/delete` | | removes the file for good; refused while a fork references the thread |

- **Native only.** The client never writes a rollout or one of Codex's SQLite files. A call goes through the session's running host, else a one-shot `codex app-server` (`initialize`, the call, stdin closed); neither needs a sign-in.
- **Fork point:** offered on a reply whose Codex turn finished, and it keeps that turn. A running turn's rows offer none. The new session is rekeyed to the id Codex mints.
- **Fork's transcript:** the parent's turns up to `history_base.end_ordinal_exclusive`, read from the parent's rollout (in `sessions/` or `archived_sessions/`), above the marker `forked from here · above is from <parent>`. With no parent file the marker reads `forked from <id> · earlier turns are not on disk`. Tokens, turns and calls count the fork's own lines.
- **Delete's confirm:** `Codex sessions move to Codex's archive, where you can restore them.`; the button reads `Delete`. The store lists `sessions/` only, so an archived session leaves the sidebar.
- **Spawned agents** (`thread_source` `subagent`) are children of their parent, opened from the `spawn_agent` call, never sidebar rows.
- **Details:** provider, id, rollout path, folder and branch, CLI version, model and effort, tokens (input, cache read, output; cache write a measured 0), forked from; the copyable command is `codex resume <id>`.

## 5. Mid-turn sends

`Capabilities::codex()`: `writes_mid_turn` true. The keys are Claude's.

| While a turn runs | Call | Then |
|---|---|---|
| Enter | `thread/queue/add {threadId, clientUserMessageId, input}` | a tray row; Codex starts it as a new turn when the running one completes (`thread/queue/changed`) |
| take a row back | `thread/queue/delete` | the prompt returns to the box |
| ⌃Enter | `turn/steer {threadId, expectedTurnId, input}` | the prompt joins the running turn; rows already queued are taken off the queue and steered ahead of it, oldest first |
| Stop | `turn/interrupt {threadId, turnId}` | settled on `turn/completed` with `interrupted` |

```
Idle ──Enter──▶ turn/start ──▶ Running
Running ──Enter──▶ Queued(n+1)            Running ──⌃Enter──▶ Steered (same turn)
Running ──turn/completed──▶ Idle, or Running on the queue's next prompt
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
3. The driver: `thread/start` and `thread/resume`, `turn/start`, streamed items retired one by one as the rollout carries each `item.id`, `turn/interrupt`, the permission and question cards, token usage, one failure per failed turn.
4. Queue and steer.

**Verified live before each step is built:** whether the queue drains after an interrupt, what `thread/queue/start` does, archiving a thread another process has loaded, and `turn/start` taking `effort: "ultra"`.

## 7. Proof

- **L1:** `EFFORTS` and its glyphs (`○◐●◉◈❖`), `fit` across five- and six-level models, the default level shown with no pick, Tab and ⇧Tab over three tabs, the queue machine's Codex cases and property.
- **L2 (offline):** Codex rows filter, open and find; a fork's transcript holds its parent's turns once; Delete leaves a Codex row in Phase 1 and archives it in Phase 2; the first send sends `SetProvider { Codex }`; a recorded `app-server` session plays a turn, an approval, a queued prompt and a steer.
- **L3 (pictures):** `chat-start-codex-tab` at every size, `chat-model-codex-narrow` (six levels, 16 pt, 640×420), `chat-model-codex`, `settings-sessions` with the Codex block, a sidebar with the three marks, `delete-confirm-codex`, a fork's marker.
- **Live (`make test-client-live`, a sandbox `CODEX_HOME`):** a new session through `SetProvider`, a model and effort applied, an approval answered, a prompt queued and one steered, a fork and an archive; the test prints `codex --version`.
