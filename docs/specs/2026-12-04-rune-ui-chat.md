# Rune client Phase 3C: the chat pane

Slice 3 of `2026-12-03-rust-rune-plan.md` (§6, Phase 3C): the unified Chat Pane for Claude Code and Antigravity in `client/`, matching the Tauri app's look (`crates/app/frontend/src/components/{Composer,ComposerDock,QuestionCard,PermissionCard,QueueTray,ActivityRow,ErrorNotice,SlashMenu,ModelChip,ModelMenu,NewSessionScreen,LiveArea,CommandOutput,OutcomeRow,KeysList}.tsx`, `index.css`) on the 3A/3B tokens, and its rules (`crates/app/frontend/src/lib/{chatKeys,escStack,liveTurn,queue*,request*,activity*,chatErrors,slash,commandList,model,modelStore,drafts,composerHistory}.ts`).

## Problem

The backend speaks the whole chat contract (`ChatCommand`/`ChatEvent`, both drivers, the host machines), but the client draws none of it: `catalog.chat` logs every envelope unbounded and nothing reads it; a new session's pane says "It starts with its first prompt." with no box. Drafts, model picks and recall do not survive a restart, a snapshot cannot rebuild a crash notice, and the Escape snapshot never sees a card or the composer.

## Non-goals

- A Terminal tab, `/login`, `!` shell commands, `/clear` following a new id: refused from the box with the Tauri line saying so.
- Writing Claude's own `~/.claude/settings.json` (Tauri's "save as default"): defaults live in the client's composer file.
- `@` file picker, rewind, usage meter, MCP prompts, subagent/background task control (Tauri's deferred Steps 6–7).
- Changing the dev profile or `scripts/profiles.sha256`.

## Decisions

- **Always on.** No setting turns the composer off: every Claude and Agy session, and `+ Claude`/`+ Agy`, gets the composer. Settings shows no chat toggle.
- **Copy per provider.** Tauri strings that say "Claude" take the asker's name (`machines::request::asker`: "Claude" / "Antigravity"): "Message Antigravity…", "Or say what Antigravity should do instead…".
- **One app-wide fold.** `catalog.chat` becomes `Arc<BTreeMap<SessionId, Arc<SessionChat>>>`, folded once in `Data::absorb` through `Floors` (a stale or replayed envelope is dropped). `SessionChat` holds the session's `LiveTurn`, open cards, activity, last failure and exit, info, settings, detached flag and a `rev`. `Returned` names each text's prompt, and the text goes to the box of the window that sent or last asked that prompt back (any window showing the session when that one no longer does), else into the stored draft, once, never once per window; a Send the host refuses drops its row and comes back the same way. The host sends `Withdrawable` whenever its queue's list changes, which ↑ takes back. `Shared::send_chat` records `LiveTurn::sent` for every `Send` so every window shows the prompt's text.
- **Window-local.** Each window keeps the composer `TextEdit` and its attachments (swapped on `show`), the ↑/↓ `Recall` position, which card it last showed, the slash and model menus, the dismissed notices and the start-screen flag. The withdrawn-text `Timed` list and each card's `CardState` live in the app-wide fold, beside the lock: showing a card in any window (or refocusing one that shows it) sends `Shown` and restarts the 500 ms dwell for every window. A window sends `TakeReturned` when it shows a session and `Snapshot` when the fold has no host generation for it.
- **Single flight.** One `RequestLock` per session, with its cards' `CardState`, lives in the app-wide fold. A card's Enter, click, digit or submit runs `step_card` and, on an answer, marks the flight before the command goes out, in the same handler. A second Enter queued in the same frame meets the flight and is swallowed (`ComposerEnter::Swallowed`), never sent as a prompt. The backend's host lock refuses a second `Answer` regardless.
- **Composer store.** `ComposerDoc { version, drafts: {key → {text, attachments, at_ms}}, picks: {key → {model, effort, mode, ultracode, at_ms}} }` at `<config>/composer.json`. Keys: a session id, `new:<cwd>` (the start screen), `default:claude` / `default:agy`. `Command::Composer(ComposerCommand::{Load, SetDraft, MoveDraft, SetPick})` → `Event::Composer { rev, doc }`, last writer wins per key, a draft with no text and no image is deleted, an image file in `stash-attachments/` stays while any draft or stash names it, entries older than 30 days are swept on load; quit flushes it. `SessionRekeyed` moves the draft and pick. Picks are replayed as `SetModel`/`SetEffort`/`SetMode`/`SetUltracode` before a session's first `Send` (ultracode, Claude's session-only toggle, is never in a `default:` pick); with no host `Step::set` updates `Session.settings`, so a snapshot agrees.
- **Pending prompts.** Prompts not yet taken are written ahead to `<config>/pending.json` on `Send` and dropped once taken or returned. Each entry names its writer's pid and start time, under a cross-process `flock`. A backend that starts with entries a dead writer left moves them into `returned.json`, so a crash of the app hands them back on the next show, as a quit or a CLI crash already does; a new session's (no file yet) go to its folder's start-screen draft.
- **Snapshot gaps.** `ChatSnapshot` gains `exit: Option<HostExit>`, `returned: u32` and the withdrawable prompt ids; `TurnFailure` gains `texts` (Edit puts them back); `Activity` gains the turn's start, the ended outcome (`done`/`stopped`/`failed` with its duration), the retry cause and time, and the background task count, so a reopened window draws the same row and notices. A provider-level `ChatInfo` cache answers snapshots of sessions never hosted, so `/` and ⌥P work before the first prompt. `SessionCreated` carries the folder's git branch.
- **Stop while Starting.** Claude follows Agy: a Stop before the prompt is taken cancels it and its text returns to the box; the draft is kept and the host stays.
- **Live rows.** `TranscriptView` keeps a live tail beside its settled rows (`state/transcript/live.rs`): a `RowKind::Live` per `ViewItem`, indexed after the settled rows by `virtual_rows`. A live prompt row is keyed `turn:<PromptId>`, which is the settled row's key (`sent_as`/`uuid`), so it never remounts. A reply that continues the file's last turn extends that row. A live reply's height is handed to its settled row's key at hand-over. A delta bumps only that row's `rev`, never `rebuild_rows`.
- **Dock.** It sits below `transcript` in `main_pane`, centred to `reading_w` (Tauri's 58 rem box, 1 rem padding). From top to bottom: the notice, the card or queue tray, the activity row (constant 24 pt), then the composer box (`auto_grow`, chip row, paperclip, context, one action button). The header and dock never scroll. The dock takes at most the pane below the header less the transcript's share (`max(8 em, 25 %)`); in a short pane the queue tray gives up rows first, then the card and the box give way to their floors: the card to its head, rows down to its first option and keys line (measured from its layout, capped by its half-pane cap and by what the activity row and a one-line box leave), the box to three lines where they fit, else as many as do, never fewer than one. A permission's input and a question's preview scroll in their own boxes (`SCROLL_PX`). A new session centres the dock under the folder, its branch and its five most recent sessions until the first `Send`.
- **Clocks.** `poll` re-arms `tx.wake_after` to the next whole second while a clock shows. The duration is a token in `tokens/chat.rs`. There are no sleeps.
- **Modules.** Pure rules live in `ccm-ui/src/chat/` (keys, button role, slash ranking and verdicts, model menu reducer, activity phrases and clock format, notice copy, attachments). State is in `state/chat/`. Views are in `views/chat/`. Tokens are in `tokens/chat.rs`. Domain and store changes are in `ccm-domain/src/backend/composer.rs` and `ccm-core/src/persist/{composer,pending}.rs`. Every file stays ≤ 400 lines.

## Keys (in the box unless noted)

| Key | Does |
|---|---|
| Enter | send, queue (Claude) or steer (Agy ≥ 1.5); while a card shows, answer it (typed text = write-in or "do this instead") |
| ⇧Enter, ⌥Enter, ⌃J, `\`+Enter | newline (`\` is removed) |
| Esc, ⌘., ⌃C | the Esc stack: modal → menu → find → card's turn → stop; never clears the draft |
| ↑ / ↓ | caret on the first / last line: queued texts back to the box (↑), else recall |
| ⌃Enter | send now (Claude) |
| ⇧Tab | focus the card or the queue tray |
| PageUp / PageDown | scroll the transcript |
| ⌥P | model / effort / mode menu (U toggles Claude's ultracode) |
| ⌘/ | shortcuts sheet |
| Tab (slash menu) | complete the command, show its argument hint |
| typing with the transcript focused | goes into the box |

## State and invariants

- Every envelope is folded once app-wide. A window's view of a session derives only from `SessionChat` plus its own window-local state.
- At most one answer per card leaves the app: the flight is set before `Command::Chat(Answer)` is sent, and it clears only on `RequestSettled`, `RequestCancelled` or `Exit`.
- A prompt's text is never lost. It is in the box, the draft store, a queued row, the transcript, `pending.json` or `returned.json`; Stop, Withdraw, a crash, a close and a quit each move it to exactly one of these.
- A live item and its settled turn are never both drawn. Hand-over keeps the top of the first visible row within 0.5 pt.
- The header and the composer box are on screen at every window size down to `MIN_WINDOW`.

## Verification

- **Domain**: `ComposerDoc` round-trips and the sweep; snapshot and activity fields; the pure rule tables ported from the Tauri `*.test.ts` (keys, recall, slash ranking and verdicts, model menu, activity phrases and clock, notice copy).
- **Core**: `ComposerStore` and `PendingStore` over temp dirs (restart, malformed file, sweep, crash recovery into `returned.json`); `Step::set` with no host; the `ChatInfo` cache; Claude Stop while Starting returning the prompt; the drivers over recorded traces (slash output, Agy detached, old Agy holding prompts, retry/tokens, rekey, a crash visible on snapshot).
- **In-process** (`ccm-ui`'s `tests/offline/chat/`, on `RealBackend` over the store fixtures and `ccm-replay`): every key above; two Enters in one frame on a question and on a permission card (one `Answer`, zero `Send`); Stop while Starting; queue Edit/Withdraw/Send now/⌃Enter; crash and quit returning queued prompts across a restart (a second backend built from the first's stores); drafts and picks surviving a restart; Agy `interaction_*`, `qN`/`qN_other` forms and an `end_turn` error notice; the 1 Hz clock; hand-over with no drift; the header and box on screen at 640×420. A picture case for each of: the start screen, streaming, queued, Claude question, Agy elicitation form, permission with security warning, slash menu, model menu and error notice. Each runs in dark and light at 1280×800 and 820×560, under the layout invariants.
- **Binary**: `app-tests.sh` walks (type and send, Esc stop, answer a card), headless.
- **Gates**: `fmt --check`, `clippy -D warnings`, `check-structure.sh`, `make lint`.
