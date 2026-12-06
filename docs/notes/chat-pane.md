# Chat pane

Drives a Claude Code session from a composer under the Manager view's transcript instead of the Terminal tab: the session's `claude` runs headless over stream-json and what the TUI offers is rebuilt as app UI. Experimental and **off by default**.

## The setting

`sessions.chatPaneEnabled` in `config.json` (Settings → Sessions → Chat pane (experimental)), default `false`. `lib/chatOffer.ts` is the one gate:

- `chatOffered(target, enabled)`: false whenever the setting is off; otherwise true for a Claude Code session that is not a frozen branch view and has a file or a folder to start in. Agy never gets chat (no headless mode).
- `newSessionTab(provider, enabled)`: `+ New` opens `manager` (the composer's start screen) only for Claude Code with the setting on; otherwise `terminal`, which starts the CLI.

With it off `App.tsx` hands `useChatDock` a null target, so no composer renders, `useChat` and `useCommandList` subscribe to nothing, no `chat_*` command is sent and no chat host starts; a pending Claude Code session's Manager view shows "Open Terminal to begin". Turning it on or off applies at once, without a restart. "Keep what chat sessions send and receive" (`captureChats`) shows in Settings only while the pane is on.

## Architecture

```
composer ──chat_send/interrupt/answer/dismiss──▶ chat commands ──▶ host pool ──stdin JSON──▶ claude -p
   ▲                                                                   │
   └──────── chat-event (owner window only) ◀── reader: Translator ◀──stdout JSON
transcript ◀── session-updated (file watcher) ◀── claude appends ─▶ session .jsonl
```

The session file stays the record: the transcript renders from it through the live tail as for any session, and the stream adds only what the file does not hold yet plus the exact run state.

**Backend (`crates/app/src/chat/`)**

| Module | Holds |
|---|---|
| `protocol.rs` | Pure. `claude_args` (`-p --input-format stream-json --output-format stream-json --verbose --include-partial-messages --replay-user-messages --permission-prompt-tool stdio --dangerously-skip-permissions`, then `--session-id` or `--resume`), `ENV` (`CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS=1`), the line builders ccm writes, and `Translator::feed(line) -> Vec<ChatEvent>` plus `status()` for the session status machine |
| `host.rs`, `host/capture.rs` | One host: child in its own process group, a writer thread owning stdin, a reader thread feeding the translator, a waiter that decides the exit; optional capture to `<config>/captures/` |
| `commands.rs` | `chat_send`, `chat_interrupt`, `chat_answer`, `chat_dismiss`, `chat_snapshot`, `chat_control`, `chat_info`, `chat_last_exit`, `chat_take_returned`, `chat_save_default` |
| `control.rs`, `info.rs` | Control requests (`interrupt`, `set_model`, `get_settings`, …) and their answers; what `initialize` reported, cached per folder in `chat-info.json` |
| `activity.rs`, `errors.rs`, `returned.rs`, `settings.rs` | The activity row's fold; failures and kept exits; prompts Claude never read, handed back to the box; model/effort defaults written as the TUI's picker writes them |

The pool is `crates/app/src/terminal/pool.rs`: `Host::Pty | Host::Chat` keyed by a fresh uuid per spawn, one host per session. Closing is one path for both kinds (`take` → `teardown` in `terminal/teardown.rs`, `CLOSE_GRACE` 3 s); delete and quit wait on it.

**Frontend (`crates/app/frontend/src/`)**: `lib/chatOffer.ts` (the gate), `hooks/useChatDock.tsx` (wires a target to the dock), `hooks/useChat.ts` + `lib/chatStore.ts` + `lib/chat.ts` (per-session chat state for the window's lifetime), `hooks/useDock.tsx` + `components/ComposerDock.tsx` (the dock and its slots), `lib/liveTurn.ts` (one look for a reply streaming, settled and reloaded), and one module per concern: `queue*`, `request*`, `activity*`, `chatErrors`, `slash`/`commandList`, `model`/`modelStore`, `drafts`, `composerHistory`, `chatKeys`, `escStack`.

## Wire invariants

- The `uuid` ccm puts on a prompt becomes that line's `uuid` in the file. A prompt Claude takes mid-turn is stored as a `queued_command` attachment with its own uuid and the prompt's as `source_uuid`; the renderer passes it on as the user turn's `sent_as`. Prompts taken together become one user line carrying `mergedSendUuids`.
- Claude emits one `assistant` event per finished content block, whose `uuid` is that block's line in the file; the translator holds it until the block's `content_block_stop`. So every live item maps to the transcript turn that replaces it.
- Main thread only: lines with a non-null `parent_tool_use_id` (subagents) are dropped.
- Unknown message types and malformed lines translate to nothing and never panic; Claude adds types between releases.
- Every unanswered control request gets a reply (an MCP `elicitation` is declined, any other unknown subtype gets an error), so Claude never waits on ccm.
- Every prompt carries `origin: {kind: "human"}`; setup (`set_model`, `apply_flag_settings`, `set_max_thinking_tokens`) is sent ahead of the prompt it applies to.
- A session is hosted by chat or by the terminal, never both; each offers to take it over from the other. A successor host never hears its predecessor's `Exit`.
- `crates/app/src/chat/testdata/sdk-wire.txt` lists every message type and control request of the Agent SDK at the pinned `claude` version (2.1.332). `make claude-version` (`scripts/sdk-wire.sh --check`) fails unless it, the stand-in and every recording match `claude --version`; `make test` only warns. Protocol facts live in kb `agents/claude-code-headless-stream-json.md`.

## Built (Steps 1–5)

| Step | Pieces | What the user gets |
|---|---|---|
| 1 | `live` | Composer, streaming, Stop/Esc, question and permission cards, hand-over with the Terminal tab, new sessions from the composer |
| 2 | `sync`, `harness` | One host pool for terminals of either provider and chat hosts; the stand-in, states, walks and checks below |
| 3–4 | `foundations`, `control`, `composer` | The dock and its slots, one Send/Queue/Stop button, keys and one Esc stack, reading column, Details popover, start screen, drafts per session, ↑/↓ recall; control round trips and `chat_info` |
| 5 | `turn`, `requests`, `queue`, `activity`, `errors`, `slash`, `model` | One look for a reply; answering from the box; queued rows with Edit/Withdraw/Send now; the activity row's clocks; a notice per failure with what to do; the `/` menu and `⎿` command output; the model chip and ⌥P menu, ⌥T/⌥O |

Each piece was walked against the real `claude` in the guided window (2026-11-21 to 2026-11-28).

## Deferred (Steps 6–8)

Not started; deferred until daily use of Steps 1–5 shows which are needed.

- **6:** `tasks` (see and stop subagents and background tasks), then `lifecycle` (a live host is visible, sleeps when idle, is the only writer).
- **7:** `images`, `files` (`@` picker), `usage`, `attention` (which live session needs you), `rewind`, `perf` (long sessions stream smoothly), `mcp`, `shell` (`!` commands), `clear` (`/clear` following the session to its new id).
- **8:** `default`: chat becomes how a Claude Code session is driven, the terminal on demand.

`/clear`, `/login` and `!` commands still need the Terminal tab, and the box says so. The terminal stays regardless: Agy has no headless driver, and `/login` and an MCP server's browser sign-in have no headless form.

## Running and testing it

- **By hand:** `CM_CLAUDE_BIN="$PWD/scripts/fake-claude" scripts/agent-app.sh restart --sandbox DIR --config '{"sessions":{"chatPaneEnabled":true}}'`. The agent copy starts a chat host only with `CM_CLAUDE_BIN` (this checkout's stand-in) or in the real-claude lane (`--real-claude`).
- **Proofs:** `scripts/proofs/chat*.sh` carry `# config: {"sessions":{"chatPaneEnabled":true}}`, which `scripts/prove` passes to `--config` and exports as `PROOF_CONFIG` for proofs that restart the copy. `chat-pane-setting.sh` has no header: it proves the default (no composer, no `chat_*` command, `+ New` opens the Terminal tab) and then the toggle both ways. Every other proof runs with the pane off.
- **The stand-in** (`scripts/fake-claude`): speaks the pinned protocol, picks a scenario by the prompt's first word, appends real-shaped lines to the session file, and never sleeps. **The contract:** `hold=<name>[:K]` in a prompt stops the turn at a named point until `scripts/hold release`; `FAKE_CLAUDE_CLOCK` fixes its times. A message it does not speak yet is recorded first: a scenario in `crates/app/src/chat/testdata/scenarios/`, `scripts/record <name>` in the lane, then the stand-in learns it from the recording.
- **States:** `scripts/chat-states.sh` is the registry of pane states; `scripts/state up | list | NAME | release NAME` reaches and holds one in the copy (pane on).
- **Walks:** `scripts/pane` reaches every state at 1400x900, 1000x520 and 700x600 and writes sheets under `screenshots/pane/`; `--base REF` compares against a base. Its checks (`scripts/proofs/lib/chat-checks.sh`: `covered`, `chat_check_no_raw_json`, `chat_check_reload`) are judged against `scripts/proofs/lib/known-faults`.
- `verify-ui` (sections "Proofs" and the chat-pane harness) holds the commands in full.

## The Rune client's pane (`client/`)

The Rust + Rune client (`client/README.md`) draws the same pane for Claude Code and Antigravity, always on: it ignores `sessions.chatPaneEnabled`, and every Claude and Agy session, and `+ Claude` / `+ Agy`, gets the composer. `docs/specs/2026-12-04-rune-ui-chat.md` is its design.

- **Backend:** `ccm-core`'s `hosts` run one host per session app-wide over `claude::ClaudeDriver` (`claude -p` stream-json, the wire above) or `agy::AgyDriver` (`agy acp` JSON-RPC, steering mid-turn from agy 1.5, holding the prompt client-side before), through the `ccm-domain` machines (host and turn lifecycle, queue/steer/interrupt, the request lock). The composer's drafts and picks live in `<config>/composer.json`, prompts written ahead of their CLI in `pending.json` (each naming its writer's pid and start time under a cross-process `flock`; handed back after an app crash, a new session's into its folder's start-screen draft), prompts handed back in `returned.json`, and each provider's models and commands in `chat-info.rune.json` (apart from the Tauri app's own per-folder `chat-info.json`).
- **Client:** every host envelope is folded once app-wide (`ccm-ui`'s `state::catalog::SessionChat`, past `Floors`); each window keeps its own box, attachments, ↑/↓ recall and menus (`state::chat`). A card's answer goes through the app-wide request lock in the same handler as the key or press, so a second Enter in the same frame, or the same card answered in another window, sends nothing; an answer the host refuses for a card already gone settles as failed, so the flight clears. A handed-back text (`Returned`, naming its prompt) goes to the box of the window that sent or asked for it; a refused Send drops its row and comes back the same way; ↑ takes back exactly the host's `Withdrawable` list. The transcript draws a live tail (`state::transcript::live`) under the keys its settled rows take, and hands over without moving the first row on screen.
- **Dock:** notices, the waiting card or the queue tray, the 24 pt activity row and the box, centred to the reading column; at short heights the tray gives up rows before the box gives up lines, and a card scrolls its rows down to its floor (its head, first option and keys line, measured from its layout) beside a box of up to three lines, so the header and the box stay on screen down to 640×420; the card's floor is capped by what the activity row and a one-line box leave, and a permission's input and a question's preview scroll in their own boxes. Its card, tray and menus scroll with hard edges, as Tauri's do.
- **Not built there:** Tauri's deferred Steps 6–8 but Step 7's `images` (pasted and dropped image attachments are built): `@` files, rewind, the usage meter, tasks, lifecycle and chat as the default; `/clear`, `/login` and `!` commands are refused from the box with the line saying so; defaults are saved in `composer.json`, never in `~/.claude/settings.json`.
- **Verification:** in process on `RealBackend` over the store fixtures and `ccm-replay` (`client/crates/ccm-ui/tests/offline/chat/`: every key of the spec, single flight, restarts from a backend's own stores, Agy's cards and forms with their wire payloads, the clocks, hand-over drift, short windows, images, two windows), picture cases in `tests/offline/pictures/chat*.rs`, and binary walks (`client/crates/ccm-app/tests/offline/chat.rs`) under `client/scripts/app-tests.sh`; real CLIs only in `make test-client-live`.
