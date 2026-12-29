# OpenCode as a fourth provider

Decided with the user, 2026-12-28: all four parts are in scope (reading sessions, guard and guidance, live chat, `ccm session`), and Delete archives. Evidence: the OpenCode 2.6.7 release binary in throwaway homes, against a scripted stand-in model and in a few short turns on real ones, and its source at that tag (section 8). [Codex as a third provider](2026-12-10-codex-provider.md), [Session orchestrator](2026-12-13-ccm-session-orchestrator.md) and [Background tasks](2026-12-16-background-tasks.md) hold unless this file says otherwise. Out of scope: a terminal sandbox switch (OpenCode has none), an unarchive action, `/goal`, the user's own `!` command, moving a running command to the background, managing saved permission rules, showing OpenCode's automations.

## 1. The invariant

**ccm is a client of OpenCode's own background service (`opencode serve --service`) and never runs a turn in a private server.** The service is the user's: their terminal uses the same one, and it outlives ccm. An OpenCode server assumes it is alone on its database, and the service, when it starts, resumes every turn recorded there as unfinished, however old, without asking whether another process still runs it. Measured:

- **A private server per session** (`opencode acp`), closed in mid-turn as ccm closes a CLI (stdin, then SIGTERM): the turn stayed recorded as unfinished in 15 of 16 runs, for the service to run again. A one-shot server for a single call ran a due automation of the user's and was closed under it; the automation was marked done.
- **The service started while `opencode run` was mid-turn:** its second command ran before the first had finished, with 4 model requests in place of 3, and the answer was printed twice.
- **A prompt through the service during an editor's turn on the same session:** both ran at once, and the editor's next command was aborted.
- **One service for ccm's client and the real terminal UI:** each saw the other's turn live, a kill in mid-turn resumed it once, and one process of 155 to 350 MB served every session, against about 500 MB per session.
- **Other programs still run private servers:** editors (`opencode acp`), `opencode run` with no service up, `--standalone` and a plain `opencode serve`. So "one server" is what ccm keeps to, not something it can rely on. Section 3 says how it tells.

## 2. Identity, start screen, settings

- `Provider::OpenCode`: `as_str` `opencode`, `who` `OpenCode`. **Order** wherever providers are listed: Claude, Antigravity, Codex, OpenCode. `forks_natively` is true; `forks_read_parent` is false, since a fork copies its rows. The mark is `glyphs::OPENCODE`, OpenCode's upright hollow rectangle (Lobe Icons, MIT), with no colour of its own.
- **Model panel.** The panel every provider has, with the same tabs, effort strip and footer. A list whose models have vendors shows them all, unnumbered, each vendor's under a header that stays at the top while its rows scroll under it. It opens with the ticked row near the middle and a row whole under the header, also when the list comes or changes while it is open: what is lit is a model, not a place. A model in use that no list names stands first, over the vendors, its levels said to be unknown. A search line under the tabs has every key of a text field, so none reaches the draft behind it: it takes text, an input method's too, digits and `⌘V`, `⌘A` marks it for the next key to replace, and copy, cut and undo do nothing. Its query splits at spaces, `-` and `/`, and each part must start a word of the name, the vendor or the id; a word also starts where letters meet digits, but not after a dot, so `6` finds GPT 6 and not GPT 5.6. What it finds is marked and the first match is lit; `↑↓` walk the matches, Enter picks, Esc clears the search and then closes the panel, and Tab clears it too. While something is typed the strip and the footer are hidden and `← →` and `⌘↵` do nothing, as they are the ticked model's and another row is lit; the panel keeps its height, or goes on filling its room. The lit row shows its id, as does one that only its id explains: cut in the middle where it is too long, as the ends tell variants apart, and whole in its tooltip. `default` is the first effort level, so a pick can be undone. Under 16 em of height the levels and `Save default` share one line. Under 28 em of width rows are closer and show no ids, and no provider's panel shows the `Tab` hint, so four tabs fit at 640×420.
- **Models** come from the service, as `<vendor>/<model>`, matched exactly since it lists a dated model beside the undated one, and `default` is sent as no effort. The service accepts any model, effort or agent and then fails the turn, so ccm posts only listed ones, and a start that names another fails before it creates or changes anything, says which there are and hands the prompt back; the next send takes what is picked then. A folder lists none, and not all of the user's rules, until its plugins are loaded, so a session is opened only then, or after 30 s refused: `OpenCode is still loading the plugins of <folder>; try again in a moment.` **The session keeps its own settings:** a model, effort or agent switched in a terminal shows in ccm and no send undoes it, as a pick made here is kept only until a host has it. ccm's daemon journals the switch, so `ccm session ls` shows it later too. A model is named without its vendor, and `default` goes unsaid.
- **Settings:** `sessions.opencode` holds `autoApprove` (default true) and `binaryPath`. With no path set, ccm runs the `opencode` on the login PATH or in the usual folders, `~/.opencode/bin` among them, where OpenCode's installer puts it, and else the one its desktop app carries: `opencode-cli` in `~/Applications/OpenCode.app` or `/Applications/OpenCode.app`, or in the `share` folder of the Linux package, whose `opencode` on the PATH is the app's window. An AppImage keeps its own where nothing outside reaches it. The beta app is no longer published, and the dev app's program calls itself `0.0.0`, which ccm refuses as older than 2.6, so neither is looked for. A missing program is told about both ways to get one, on Linux without the AppImage. OpenCode names its own sessions. Its account limits show only while the service runs, and are asked for again each time the popover opens until it does.
- `Capabilities { steers: true, queues: false }`. **ccm holds the queue**: OpenCode's own starts by itself after a failed turn, and after a Stop with the next prompt or background result.

## 3. The service

ccm finds it through `$XDG_STATE_HOME/opencode/service.json`. It checks that the process named there is alive and older than the file before it connects, or the password would go to whatever holds the port. Then `GET /api/info` must answer with that pid and version. A service of 2.6 or later is used, also when it differs from the binary.

**Who may start it.** A start resumes old turns, runs overdue automations and leaves a process behind, so only the user's own act on an OpenCode session does it.

| Act | Service |
|---|---|
| Choosing the OpenCode tab for a new session, when no model list is saved; a send by the user, an automation or `ccm session`; a fork; a Delete | started |
| It dies under an open chat (nothing answers any more, and `service.json` is still there) | started, and the turn resumes. Meanwhile the chat says `OpenCode's service stopped answering; starting it again` |
| Someone stops it (`service.json` is gone too, which a slow shutdown removes last) | left stopped until the next send, also one that waits in ccm's queue. A running turn says `OpenCode's service is stopped; your next message resumes this turn` |
| Showing a session, a merely preselected tab, the usage popover, `ccm space doctor` | only asked, if it runs |

**When ccm refuses,** and the exact words. A failed start shows the last line `opencode` printed.

| Case | Sentence |
|---|---|
| Older service | `OpenCode 2.6 or later is needed; its service runs <version>.` |
| `disabled: true` in its config; a start would put two servers on one database | `OpenCode's background service is switched off, and ccm chats only through it. Switch it on with: opencode service set disabled false`, where the desktop app's own program is named by its path |
| ccm is sandboxed | `ccm's daemon runs inside a sandbox, and the service would keep that sandbox for your own sessions. Restart it outside: ccm daemon reload` |
| Start, while another program is mid-turn | `OpenCode is working in another program (opencode run, pid 4242), and starting its service now would run that turn twice. Send again when it has finished.` |
| Start, and the interactive shell names other folders; the sentence names the variable | `Your terminal sets XDG_DATA_HOME in a file only interactive shells read, so ccm looks in another folder. Move it to ~/.zprofile, then run: ccm daemon reload` |
| Open, and the session is not in the database ccm reads | `OpenCode's service keeps its sessions in another database than the one ccm reads (<path>); check OPENCODE_DB.` |
| Open, and the session is gone or archived | `This OpenCode session was archived or deleted; it can't be continued here.` |
| Send, while another program runs this session | `OpenCode is working on this session in another program (opencode acp, pid 4242). Send again when it has finished.` |
| A prompt another client's Stop left waiting | `Another OpenCode window stopped this before it started.` |
| Delete, while a turn or background job runs | `OpenCode is working on this session; stop it first, then delete again.` |

- **Commands:** a lock lets twenty waiting chats run one `opencode service start`, and only the `/api/info` check decides whether it worked, within 30 s. ccm never calls `service stop`, `restart` or `set`: `stop` signals whatever pid the file names. A service started from the desktop app's bundle runs on when the app replaces itself, and the next start runs the new one.
- **Hosting** is every provider's: one shim per session holds the queue, the card lock and the buffered events, with its own event stream. The service holds the turn, so a turn outlives a ccm crash and the next host finds it by resync. A prompt that crosses its host's end comes back once, with a line that says so. The service's memory is charged to no session.
- **Its environment.** The service keeps its starter's environment for good, and the user's terminal then lives with it: started without the vendors' API keys, it made a terminal that had them fail with `Model unavailable`. So a start gets what an interactive login shell prints (`$SHELL -ilc`, 5 s, else `-lc`) when it is run without ccm's, Claude's and OpenCode's session variables. What the user's own files export stays, `OPENCODE_CONFIG` included. A folder that shell leaves unnamed is the one ccm reads. No vendor's key counts as foreign.
- **Who runs a turn.** One pure rule, asked by a send, a resync, Delete and a start. No open turn: nobody. The service, if it runs, lists the session in `GET /api/session/active` (asked again after 1 s, as it is empty for about 30 ms after a start): the service. An OpenCode program other than the service has the database open and started before the turn: that program. It is known by its name, `opencode`, the desktop app's `opencode-cli` or Nix's `.opencode-wrapped`; the app's window runs no turn. Else nobody, since its program was killed. Right in 9 of 9 cases, in under 10 ms beside the calls; a program that opens and closes files meanwhile is found too, which macOS's own lookup of who has a file open passes over half the time. A turn can end in the millisecond it began in, and the next begin in that one: with `busy` and `idle` equal, one is open only if rows follow the last end.

## 4. Session state machine

A turn is one `session.execution.started … succeeded|failed|interrupted`, whichever client's prompts it holds. The translator is pure: it takes events, answers and ticks, and returns calls and chat events. The first region is the connection, the second the turn; a turn stays open while the connection is down. `Posted` is a prompt sent whose turn has not started.

```mermaid
stateDiagram-v2
    [*] --> Hosted: send
    state Hosted {
        [*] --> Down
        Down --> Opening: first stream open
        Opening --> Up: new session created
        Opening --> Syncing: existing session opened
        Down --> Syncing: stream open again
        Syncing --> Up: reads walked, then held events
        Opening --> Down: stream ended
        Syncing --> Down: stream ended
        Up --> Down: stream ended, turn kept
        --
        [*] --> Idle
        Idle --> Posted: prompt
        Idle --> Running: another client or a background result starts a turn
        Posted --> Running: execution.started
        Posted --> Idle: refused, or parked by another client and withdrawn
        Running --> Running: steer, card, or the service resumed the turn
        Running --> Idle: succeeded, failed or interrupted
        Running --> Posted: ended before taking our steer
        Posted --> Stopping: Stop
        Running --> Stopping: Stop
        Stopping --> Stopping: execution.started again, so interrupt again
        Stopping --> Posted: ended before taking our steer
        Stopping --> Idle: turn ended, settle check, or service stopped on purpose
    }
    Hosted --> [*]: closed, session deleted, or service refused
```

- **Events and resync reads change state, a 2xx answer never does:** withdrawing a prompt answers 204 also when it was already taken.
- **Calls run one at a time, in order.** A Stop is: withdraw each of our untaken prompts, interrupt, read the inbox, read the session. In that order 251 of 251 were clean; with a withdrawal sent before its prompt was answered, 11 of 146 were not. A Stop ends on the turn's last event, or on a check each second that finds the session idle and nothing of ours waiting. `ccm session stop` between turns cancels every background job listed, whoever started it, and stops the turn that a cancelled subagent wakes.
- **Starts and ends are ordered by their own stamp** (time, then id), which the event and its stored row share. Anything not newer than the newest known end is ignored. **A resync** holds new events and reads the inbox, the messages, then the session, because a prompt only moves from inbox to messages. It walks the rows after the last known end, oldest first. 825 of 825 resyncs placed at the critical moments came out right; without the stamps some left a session running forever.
- **Lost answers:** a call is sent again, except a slash command (it would run twice), a prompt since withdrawn or stopped (it would run), and an interrupt, which goes only to the turn it was meant for. During a resync a lost prompt waits for the reads, which may find it.
- **Owner:** unknown until the first delivered prompt, then ours, or shared for good once another client's prompt is in the turn. A turn woken by a background result belongs to whoever started the job; the job stays counted until that turn has begun, or for a second, so the chat never looks done in between. A subagent that our slash command starts without a turn is ours. Our prompts carry `metadata.ccm.prompt`.
- **Failures:** a prompt whose turn failed before taking it comes back with that failure, not as another window's doing. A `/compact` that fails fails its turn only if the turn did nothing else; otherwise the turn ends as the service says, and a notice names the compaction.

| Hazard | Invariant | Property test |
|---|---|---|
| 204 for a taken prompt; a steer at a turn's end; a Stop racing the send | Each prompt ends once: completed if and only if the service ran it, returned if and only if it never will while ccm is connected | `each_prompt_is_answered_or_returned_once` |
| A Stop with no last event (1 in 50); one heard twice, late, or read first | Every running turn ends exactly once, and only when the service is idle or stopped | `every_turn_ends_once` |
| A waiting prompt wakes with any other work | No prompt of ours is in the inbox of an idle session | `nothing_of_ours_waits_in_an_idle_session` |
| A card closed without a word | Settled, the open cards are the service's open requests, subagents' included | `open_cards_are_the_services` |
| Another client's turn | ccm answers by itself, and on close interrupts, only turns of its own | `a_terminals_turn_is_never_ours` |
| Another program's private server | Nothing of ours is posted while it runs the session's turn, and no turn opens for it | `another_programs_turn_is_left_alone` |
| The stream drops anywhere | Prompts, cards, tasks, settings, texts and turns equal those of the same run without the drop, except another client's turns that fell wholly inside it | `a_drop_changes_nothing` |
| The service crashes | A turn it resumes is one turn, and gets its environment again before its next command | `a_restart_is_not_a_stop` |
| It crashes or stops during a Stop | The resumed turn is interrupted before its second step | `a_stop_survives_a_restart` |
| A lost answer | Calls sent again leave the service as if sent once, and a slash command is never sent twice | `a_lost_answer_changes_nothing` |
| A subagent asks after its parent went idle | Its card outlives the parent's turn, and the answer goes to the subagent | `a_childs_card_outlives_its_parents_turn` |
| Close | A clean close leaves no prompt, turn, job or permission rule of ours, and another client's turn untouched | `close_leaves_nothing_of_ours` |
| Nothing checks a model when it is set | Only listed models, efforts and agents are posted, and a start that names another posts nothing | `only_listed_settings_are_sent` |

## 5. Ids and the shared database

- **A session** is OpenCode's own `ses_…` id everywhere, compared without case, and minted by ccm for a new one. Its path is `<database>/<ses_…>`, built and parsed only by `Locator`, since every session shares one file.
- **A message** is the UUIDv5 of its `msg_…` id, **a part** the UUIDv5 of `msg_…:<index>`, from one function the reader and the driver share. The index is the part's order of arrival, which matched the stored row in 312 of 312 messages. So a live item knows its row from its first event, and none is matched afterwards. A transcript lists a part's id once it is finished, which retires the live one as its row draws. A live tool call has its part's id too, never the provider's, which repeats.
- **Reading:** read-only, never `immutable=1` while the write-ahead log holds data, and never `DbStamp`, which drops the locks of other readers in the process. A session changed when its `event_sequence.seq` moved. ccm writes nothing to the database. Listed are sessions with no parent, not archived, holding at least one prompt, skill or `!` command; one run elsewhere shows Running while its row says so and the service lives.
- **Folders:** the XDG defaults, with `OPENCODE_DB` moving the database alone and `OPENCODE_CONFIG_DIR` the settings folder. The daemon resolves them once, before anything reads them. `CCM_OPENCODE_HOME` is for tests.

## 6. Permissions, guard, spawn parent, fork, Delete

- **Auto-approve on:** ccm sets no rules, and answers `once` only in a turn that is ours, when the request offers "always" and no policy requires asking. Otherwise the card shows, naming another OpenCode window when the turn is shared. A subagent's requests follow the turn that started it.
- **Off:** the session's rules are `ask` for `shell`, `edit` and `external_directory`, then every rule of the session's agent after its last catch-all, so the user's `deny` and narrower `allow` win. MCP tools do not ask. The rules are on the session, so its terminal asks too, and the settings hint says so. ccm replaces or clears only an empty list or its own, and clears it on close, on a fork and with auto-approve on.
- **Answers:** a denial always carries words, or the whole turn would end. "Always allow" names its action and patterns and says that it covers the project and the terminal. An MCP server's question names no session, so it shows in every chat of its folder with a running turn. A question that no card can draw is sent back only from a turn that is ours; any other, an MCP server's included, gets a card that says to answer it in a terminal or skip it.
- **Guard and guidance,** per workspace: `.opencode/plugins/ccm-guard.js` runs `ccm hook pre-tool-use` before every tool, and `.opencode/opencode.json` lists the type's rules and the space's `AGENTS.md`, which OpenCode finds by itself only under the home folder. It reads the other `AGENTS.md` files itself. It skips a plugin that fails to load without a word, and the session then runs unguarded, so `ccm space doctor` asks a running service for the plugin's state in each workspace it has open.
- **Spawn parent:** ccm sends a session the login variables, `CCM_SESSION_ID` and the parent and run variables after opening and after every service restart. A terminal on the same session overwrites them, so nothing relies on them: `OPENCODE_SESSION_ID`, which the service sets on every command, comes before `CCM_SESSION_ID`. In a subagent it names the subagent, whose commands also lack what ccm sent the session, so the daemon walks up to the top session: for a spawn's parent, for the caller `ccm workspace archive` leaves out, and for the automation run a spawn counts in, which it takes from that session, if ccm hosts it, whenever the command names none.
- **Fork** keeps the turn it is offered on: `POST …/fork` before the row after that turn's end, or of the whole session when it is the last. Only a finished turn offers it.
- **Delete archives:** `PATCH {"archived": true}`, after closing an idle chat of ours. OpenCode would archive a busy session and let it run on, so ccm refuses (section 3). The dialog says `OpenCode sessions are archived, not erased. OpenCode stops listing them; search it for a session's id to open one.`

## 7. Older peers

- **Desktops:** a peer that does not know the word `opencode` drops its connection, so the daemon leaves OpenCode out of every event, and refuses to open its sessions, unless the desktop declares the `opencode` capability. A desktop offers OpenCode only on a machine that declares it, and sends nothing about it elsewhere. Turning to a start screen's tab is a command of its own (`ChooseProvider`), as work not made yet has no session to name.
- **`ccm`:** a spawn on OpenCode needs line protocol 4, and with an older daemon the refusal names the daemon as the older side. An older `ccm` could not read a reply that names OpenCode, so it gets a listing without the OpenCode sessions, counted as omitted.

## 8. What was run on 2.6.7

- **Run:** every service state above; turns with text, tools, permissions, questions, steers, Stops, retries, compaction, subagents, background jobs, commands, model switches and files; the real terminal UI beside a ccm-style client; resync after a drop, kill, stop and restart; replacement by a copy that called itself 2.6.8; private servers beside the service; fork and archive; guard plugin and guidance; the sandbox test on macOS 27.2. ccm's own driver, through the app's backend and through shims: a start refused beside `opencode run`, in a sandbox and by a `.zshrc`, a card, a question, a steer, Stops 0 to 60 ms after a send, commands, another client's turns, a kill in mid-turn and in mid-Stop, a stop on purpose that took 0.1, 2 and 12 s, eight chats over one crash (one start), 25 turns with their steers, and cards and a job, over a connection that broke, a ccm that died in mid-turn, a subagent's card, an MCP server's question, fork, archive, models, limits, a daemon reload with a card open and one in mid-turn with a prompt queued, and starts under zsh and nushell. The desktop app's program, copied into a sandbox's own `OpenCode.app`: a session, both refusals beside its own `run`, and a new bundle that called itself 2.6.8 put in its place in mid-turn, after which the turn, new sessions and their tools went on in the old one. Every `ccm session` verb, on the built `ccm`: a session's whole life, a cold resume after a switch in a terminal, the refusals, a spawn and an archive from a session's and a subagent's shell, a stop of a background command and of a subagent, working or asking, a spawn and a cold send with a model or effort not listed, an automation that asks, is reloaded, answered and cancelled, and one whose session lost ccm's variables.
- **Read in the source only:** a resumed turn fails after 10 resumes; the 503 of a starting service; the fields of Go and budget limits; opening an archived session by its id in the terminal. **Not run at all:** Linux, the desktop app's package there included; the desktop app itself beside ccm; a real upgrade by OpenCode's updater; a Mac asleep with a stream open; Go and budget refusals; moving a session a terminal has open; whether macOS privacy prompts then name ccm.
- **Accepted limits:** a Stop names no turn, so it stops a terminal's turn that starts in the same milliseconds. A terminal's prompt sent within milliseconds of our slash command can be taken for it. An idle editor opened before an unfinished turn blocks a start until it is closed. A Stop pressed while the service is stopped is forgotten when the chat closes. Job lists, job cancels and limits are experimental calls: a failure there means none shown, never a failed chat. OpenCode starts its file watches on its main thread, so while other programs keep macOS's one file event daemon busy its service answers nobody for seconds: a new chat's first answer took 10 s in place of 0.5, and a SIGTERM went unheard for 10 s.

## 9. Proof

1. **Recordings:** the translator plays recorded streams (`client/crates/ccm-core/tests/fixtures/opencode-wire/`), and every live item hands over to its row, once.
2. **Properties:** section 4's table, against a pure model of the service that steps between two reads of one resync and lets a row be read before its event is heard. Without both, the resync faults cannot appear.
3. **`FakeService`** (`crates/core`'s `testkit`): a loopback server that plays a recording of ccm's own driver and fails on any request that differs. It carries the host, daemon, `ccm session` and picture tests, with a test's own holds and stops and the recording's drops, restarts and stored sessions; its times are those of the playing. No offline test starts `opencode`.
4. **Pictures:** beside Codex's, the four tabs and the panel at every size, sidebar and filter, every tool's card, a streaming turn, permission, question and queue, a stopped service, a refused start, fork, details, delete words, settings and limits.
5. **Live (`make test-live`):** the installed binary with a service, home and port per sandbox and a shell that reads none of the user's files, ended by SIGTERM and checked for leaks by the files it has open. A scripted model drives the lifecycle, so it needs no sign-in, and OpenCode's file watches are off. One test holds OpenCode's tables to the text the test databases are made from, and one asks a real model, only with a key in `CCM_LIVE_OPENCODE_KEY`.

**Where it lives.** `crates/core/src/store/opencode/` reads: folders, `Locator`, ids, discovery, transcript, subagents, and `registered` for `service.json`. In `client/crates/ccm-core/src/`, `wire.rs` and `wire_driver.rs` are what every wire driver shares, `http.rs` is a loopback client another thread can abort, `service_driver.rs` has the stream, call and clock threads, `login_shell.rs` reads what the user's shell exports, and `opencode/` holds `translate` (section 4), `whose` (who runs a turn), `rules` (permissions), `service` (find and start), `driver` and `calls` (fork, archive, models, limits, the guard's state).
