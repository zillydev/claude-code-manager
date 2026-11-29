---
name: verify-ui
description: Use before handing any claude-manager change to the user for verification, whenever you need to see or click the real app UI, and whenever the user asks to brainstorm or discuss how the UI looks or should look (button placement, layout, a redesign): look at the screens before reading components. Starts a hidden copy of the app (scripts/agent-app.sh) and drives it with scripts/ui — screenshots, DOM, clicks, typing, console errors — without touching the user's own window or focus.
---

# Verify a change in the real app

The user does only the final check, from your screenshots. Before you stop and ask for it, exercise the change yourself in the hidden agent copy of the app and fix what you find.

## The agent app

`scripts/agent-app.sh start` builds the debug binary and launches it with `CM_AGENT=1` (see `crates/app/src/agent_bridge.rs`):

- never activates, no Dock icon, its window is fully transparent, ignores the mouse and sits behind every window, so it never steals focus or moves the user's Space;
- runs its own Vite server from **this checkout**, on the checkout's own port, so frontend edits hot-reload into it;
- uses a throwaway config dir (`/tmp/ccm-agent-<hash>/config`) and its own WebKit data store (`CM_DATA_STORE`, under `~/Library/WebKit/claude-code-manager-app/WebsiteDataStore/`: localStorage, IndexedDB), so the user's config, bookmarks, session meta, status file and web storage are untouched. Each `start` and `restart` empties both, so nothing an earlier run or another worktree's copy wrote reaches it; `--keep-state` keeps them.

Without `--sandbox` it reads the user's real `~/.claude` and Agy (`~/.gemini/antigravity-cli`) sessions. Treat them as read-only: never press delete, fork, rename or anything that writes a session file.

The copy starts Claude Code only with `CM_CLAUDE_BIN` and a sandbox, or in the lane; nothing else starts. A Claude Code Terminal tab runs `CM_CLAUDE_BIN`, and only when `CLAUDE_CONFIG_DIR` is a sandbox (`agent_bridge::claude_sandbox`: an absolute path, not the real `~/.claude`, neither inside nor around it, links resolved, no entry leading into it; the real one is found from the account, not `$HOME`), which the tab's process gets resolved. Without `CM_CLAUDE_BIN` the tab says so where claude would have run. `agent-app.sh` accepts no `CM_CLAUDE_BIN` but this checkout's `scripts/fake-claude`, refuses a `--sandbox` on the agents' or the guided sandbox, and makes every directory flag absolute; the real `claude` runs only in the lane (below), and `scripts/claude-tap` only with `--real-claude --tap`. As a backstop the agent copy refuses delete and fork (`agent_bridge::refuse_in_agent_for`) unless that provider's store is a sandbox (`--sandbox`, `--agy-sandbox`) apart from the real one and the target is inside it, showing an error instead; guard any new command that writes a session store the same way. A command that opens another app on the user's screen goes through `agent_bridge::outside_effect`, which the copy records for `scripts/ui effects` instead of doing.

| command | when |
|---|---|
| `scripts/agent-app.sh start` | once; a no-op when already running (with flags it refuses then: `restart` sets a running copy's sandbox or lane) |
| `scripts/agent-app.sh restart` | after any Rust change (frontend changes hot-reload) |
| `… --keep-state` (`start` or `restart`) | what survives a restart: the copy comes back with the config dir, the web store and the port its origin is on as the last run left them. Give the sandbox flags again. To check what a ⌘Q writes, `scripts/ui key cmd+q` (and the page's prompt, if it asks), then `start --keep-state` |
| `scripts/agent-app.sh restart --sandbox DIR --agy-sandbox DIR` (also `start`; either flag alone works) | run on a sandbox Claude config dir (`CLAUDE_CONFIG_DIR`) and a sandbox Agy root (`CCM_AGY_ROOT`), e.g. from `scripts/guided.sh`, instead of the real `~/.claude` and `~/.gemini/antigravity-cli`. With one flag the other provider gets an empty root, so a sandboxed copy never shows real sessions |
| `… --config JSON` (`start` or `restart`) | the config the copy starts on, written as its `config.json` (serde fills what it leaves out; anything but a JSON object is refused, since the app would read it as all defaults), e.g. `'{"sessions":{"chatPaneEnabled":true}}'` for the chat pane |
| `… --agy-home HOME` | the home the copy may start `agy` under (`CCM_AGY_HOME`); without it the terminal refuses `agy`, which writes to `$HOME`. Put the Agy sandbox at `HOME/.gemini/antigravity-cli` so what it writes is what the copy lists |
| `scripts/agent-app.sh restart --real-claude [--tap]` | the lane: the installed `claude` (or `scripts/claude-tap` with `--tap`) in the copy's Terminal tabs, on Haiku, on the agents' sandbox. For what only the real CLI can answer |
| `scripts/agent-app.sh restart --real-agy` | the agy lane: the installed `agy` in the copy's Terminal tabs, under the agents' agy home, whose Agy root the copy lists. Combines with `--real-claude` |
| `scripts/agent-app.sh stop` | when done; quits through the app's own quit path, as Quit anyway does (a signal only for an app that does not end in 10 s), so what quitting writes is in the config dir; runs `scripts/sandbox-cleanup` on the copy's Claude sandbox when that script exists, and releases the lane |
| `scripts/agent-app.sh logs [n]` | backend stderr, panics |
| `scripts/agent-app.sh paths` | the copy's state and config dirs |
| `scripts/agent-app.sh list` | every running copy, its worktree and memory; the sandboxes' holders |

Never run `make dev` yourself — that launches the user's own window.

### The lane

The agents' sandbox (`scripts/real-claude.sh path`: `${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager/agents/claude`) is a Claude config dir the user logged in once. Never move it or touch its login. `--real-claude` claims it (`scripts/real-claude.sh claim`), refuses unless it is logged in, sets its `settings.json` to `{"model": "haiku"}`, and starts the copy on it with `CM_CLAUDE_BIN` set to the real `claude`, not the `claude-tracked` wrapper. One worktree holds it at a time: `scripts/real-claude.sh status` names the holder and says `login=yes|no`. A claim is live while the holder's copy runs on that sandbox or the process that claimed it (a recording) still runs; otherwise it is stale and the next claim takes it. `stop`, or a restart without `--real-claude`, releases a claim whose claimer has ended, and a lane start that fails gives its claim back; `scripts/real-claude.sh reset` empties its `projects/` and keeps the login.

The lane runs a session only when its cwd is under the copy's state dir (`$(scripts/agent-app.sh paths | sed -n 's/^state=//p')`): with every permission skipped, a session elsewhere would take that folder's project settings and hooks. `scripts/lane-fixture.sh` writes such a session into the agents' sandbox and prints its id and cwd; `+ Claude` with a folder you made there starts a new one. The TUI asks to trust each new folder (`ArrowDown`, `Enter`), and may ask for a theme or accept the bypass-permissions warning first; answer with `scripts/ui key`. Read the TUI with the `.xterm-rows` text, as `scripts/proofs/agy-terminal.sh` does.

### The agy lane

The agents' agy home (`scripts/real-agy.sh path`: `${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager/agents/agy-home`) is a `HOME` the user signed `agy` into once, with `scripts/real-agy.sh login` in their own terminal. Under that `HOME` macOS finds no login Keychain, so `agy` keeps the sign-in in a file inside it and never reads or writes the user's Keychain item (`svce=gemini`, `acct=antigravity`, not scoped to `HOME`); never run `/logout` there. `--real-agy` claims it (`scripts/real-agy.sh claim`, its own holder beside the Claude lane's, the same rules from `scripts/lane-lib.sh`), refuses (exit 2) unless `scripts/real-agy.sh status` says `login=yes`, and starts the copy with that home as `CCM_AGY_HOME` and its `.gemini/antigravity-cli` as the Agy root. `scripts/real-agy.sh reset` empties its conversations and keeps the sign-in. Start sessions in a folder under the copy's state dir, as in the Claude lane.

### Real-CLI smoke

`make smoke-real` (`scripts/smoke-real.sh [claude] [agy]`, both by default) checks both lanes are logged in before spending a turn, then per CLI resets its lane, restarts the copy on it and runs `scripts/smoke/<cli>.sh` against the installed binary: a new session's reply shows and tails, the Terminal tab survives a switch, a reload and a close/reopen race, a fork taken while the CLI holds the session open is valid and readable by the app and `ccm sessions`, Global Find jumps to a sentinel from the fresh session, and each CLI ends when its tab closes. Its EXIT trap stops the copy, releases both lanes and fails on any CLI process that outlived the copy. It saves screenshots and a log per CLI under `screenshots/smoke-real/`. Its walks follow the proofs' rules (no sleeps; assert what the user sees), with longer timeouts for real turns. It is not part of `make proofs`: the proofs' stand-ins (`scripts/fake-claude`, `scripts/fake-agy`) write whole turns at once and hold no real locks, so a change to a CLI's lifecycle or to working on a session a CLI holds open is verified here (AGENTS.md, "Definition of done").

### Parallel sessions

Each worktree runs its own copy: the state dir, socket, Vite port, WebKit data store and build all follow the checkout path, so a worktree's `scripts/ui` only ever drives that worktree's copy, even while other sessions build or drive theirs. A fresh worktree's first `start` clones the `target/` and `node_modules` of the sibling checkout that built most recently and is not building now (APFS copy-on-write, no extra disk), then cleans the packages whose build-script outputs name another checkout's path (on today's tree, `tauri`), so the clone keeps building after that sibling is removed; it is ready in about 25 s instead of a full cold build. `scripts/agent-app.sh donor` names the checkout it would clone.

`scripts/agent-app.sh list` names every running copy on the machine: its worktree, uptime, what its Claude sessions come from (a sandbox, the lane, or the real `~/.claude`), and the memory of its app, its web content process, its Vite server and every process the app started (chat hosts, terminals), then who holds the guided and the agents' sandboxes. A copy holds about 0.5 to 1 GB; read `list` before starting another, and `stop` yours when you finish.

## Driving it: `scripts/ui`

Targets are a CSS selector, `text=Label` (innermost visible element with that text) or `X Y` in CSS px (`X,Y` where a verb takes two targets). Every verb exits 0 when it did what it says, 1 when what it waited for or checked did not hold, 2 when it could not run. All input is an event sent to the webview: the pointer never moves and the system pasteboard is never written or read.

```sh
scripts/ui snap --width 1000          # PNG path (2x pixels); open it with Read and look
scripts/ui text [selector]            # visible text, cheaper than a screenshot
scripts/ui find 'text=Compact'        # matches with boxes
scripts/ui click 'text=Settings'      # real, trusted clicks (scrolls into view first, and lets the scroll land)
scripts/ui click --right 'text=Question 3'   # opens the page's own right-click menu
scripts/ui click --mods cmd '[data-session-id="…"]'   # a click with keys held: ⌘-click picks another row
scripts/ui click 'input[placeholder^="Filter"]'; scripts/ui type 'query'
scripts/ui key Escape; scripts/ui key cmd+k; scripts/ui key shift+Tab
scripts/ui key cmd+a; scripts/ui key Backspace   # ⌘ keys the page doesn't take run the app menu item, as in the real app
scripts/ui wait 'text=Loading…' --gone --timeout 30
scripts/ui until 'document.querySelector("#x")?.getBoundingClientRect().top >= 0' --timeout 5   # a page expression holds
scripts/ui js 'document.querySelectorAll(".row").length'
scripts/ui js --body 'const r = await something(); return r'
scripts/ui logs [--clear]             # console errors/warnings, uncaught errors, rejections
scripts/ui effects [--clear] [--wait TEXT]   # what the copy would have done outside itself (opening Zed): it records instead
scripts/ui resize 900 700             # layout at other sizes
scripts/ui windows; scripts/ui -w win-1 snap
scripts/ui focus [--blur]             # the page hears its window gain focus, as when you click into it
scripts/ui hover '[data-session-id="…"]'   # a real hover: CSS :hover and a trusted mouseenter (--js: synthesized JS events, no :hover)
scripts/ui unhover                    # the hover off every element (exit 2 if it stays)
scripts/ui scroll 'text=Question 3' --by 400   # native wheel at the target, ≤120 px a tick; returns once it held for two frames (exit 1 if nothing moved)
scripts/ui drag 900,300 1150,300 --steps 6     # down, drags, up: selects text, moves a splitter
scripts/ui compose 'input[placeholder^="Filter"]' '日本' --steps に にほ   # input-method typing at the end of the field's text: composition events, then the text
scripts/ui paste TARGET --text 'hi' --file a.png   # a paste event carrying them; uncancelled text goes into an editable target as ⌘V puts it (a native insert: the field scrolls to the caret)
scripts/ui drop TARGET --file a.png   # dragenter, dragover, drop carrying the files; prints whether the page accepted it
scripts/ui clipboard [--clear]        # what the page copied: Copy buttons, execCommand, ⌘C, ⌘X (which also cuts), Copy as image (⌘V is refused: use paste)
scripts/ui pasteboard                 # the system pasteboard's change count: compare it across your own steps only, since a copy the user makes meanwhile moves it too
scripts/ui snap --element 'TARGET' [--pad 8]   # just that element's box
scripts/ui snap --still               # hover moved off, animations and the caret stopped, [data-clock] hidden
scripts/ui frames --mark '[data-seg-id]' --until 'EXPR' --timeout 5 [--strip 6]   # boxes and scroll every frame: prints the log's path
scripts/ui check covered [--controls SEL]   # visible text under a button or link that is, or sits in, a fixed, absolute or sticky box (up to its scroller)
scripts/ui check still --mark '[data-seg-id]' --during 'CMD' --until 'EXPR' --timeout 10   # rows above a change stay put; a live block settles in place
scripts/ui check pinned --during 'CMD' --until 'EXPR' --timeout 10   # a reader at the bottom stays there; one scrolled away sees nothing move
# still and pinned exit 2 on a run they cannot judge: marks that matched nothing, fewer than two frames, dropped frames
scripts/ui check interactive          # every visible enabled control: a hit box of 8px+, cursor: pointer, and its own centre takes the click
scripts/ui check layout               # nothing scrolls sideways that shouldn't; no text squeezed to nothing or clipped without an ellipsis
scripts/ui check contrast             # text against what is drawn under it: 3:1 for all, 4.5:1 for body text in the theme's text colour
scripts/ui check hover-stable [--selector SEL]   # real hover over each row (sessions, menu items): no height change, no touching pills
```

### What each check judges

- **`interactive`**: buttons, links, `role=button|menuitem|option|tab` and rows with a click handler but no role. Disabled, `inert` and `aria-hidden` ones are skipped, and so are fields (for the cursor). The hit test lands at the centre of the part in view. It may land on the control, a descendant, or an ancestor that takes the click. Content under a floating layer (a menu, a popover, a dialog's backdrop) is covered on purpose. A floating control under anything is buried (a dropdown under the page), and so is a page control under more page.
- **`layout`**: the page, or a vertical scroller, scrolling sideways is a fault, unless it is `pre`, `code`, a table, the terminal, `[data-scroll-x]` or its classes say `overflow-x-auto`/`overflow-auto`. Text with its own characters squeezed under 1px is a fault, as is text cut by its ellipsis to under two characters' width. So is text running past the edge of an `overflow: hidden` box before any scroller, with no ellipsis, line clamp or mask ending it.
- **`contrast`**: each element with text of its own, its colour (times its ancestors' opacity) over its backgrounds composited out to the page. A background image or gradient is not judged. Body-size text in `--color-text` needs 4.5:1; everything else, dim metadata included, needs 3:1. Disabled controls and the terminal are exempt.
- **`hover-stable`**: up to 40 rows in view, each hovered for real (`simhover`) with every row's height sampled after two frames, then `unhover`. Two neighbours in one list both drawn as pills (a fill of their own, rounded) must not touch, before any hover or while one is hovered.

### Checks on every proof

`scripts/prove` runs `check interactive` and `check layout` in every open window after each proof, as it reads the console. A fault fails the proof ("check faults"), and the log lists them under `checks:`. Fix the UI rather than the check. A screen that is right but trips one shows the check is wrong: change its judgement in `scripts/ui-page/checks.mjs` with a `node --test` case. `contrast` (both themes) runs in `scripts/proofs/settings.sh`, and `hover-stable` in the menu proofs and `scripts/pane`.

The agent copy's page reads as active (its window answers `isKeyWindow`, though AppKit's key window stays the user's), so simulated moves set a real `:hover`: a hover-only control, like a row's ⋯, can be hovered and clicked. It is made active once per window, followed at once by a move off every element, so no page starts hovered at the user's real pointer. A click still leaves `:hover` on what it clicked; `unhover` clears it. The window never takes real focus: `scripts/ui focus` (or `--blur`) sends the page the event Tauri sends on focus, which is what makes opening a session count as viewing it; `document.hasFocus()` answers what it last said, across reloads, and the app's quit prompt goes to that window (else `main`). In the copy, `navigator.clipboard`, `execCommand('copy'|'cut')` and ⌘C/⌘X record into `scripts/ui clipboard`; a trusted `dragstart` is cancelled, so `drag` never starts a system drag that would end at the real pointer. The copy's dates are in UTC, whatever the machine's zone: the page's `Date` constructor, local getters and setters, `getTimezoneOffset` and a zone-less `Date.parse` read UTC (the WebContent process never sees the app's `TZ`, so `agent_bridge` pins them), formatters use UTC and en-US unless a call names a locale or zone (`[]` counts as none), and the backend runs with `TZ=UTC`. Native menus and dialogs are not driven. `scripts/ui --guided` only reads and snaps.

The frames log is `{"marks": [SEL…], "dropped": N, "until": <ms or null>, "frames": [{"t", "dt", "scroll": {"top", "height", "client", "y"}, "boxes": [{"mark", "id", "kind", "key", "x", "y", "w", "h", "block"?}]}]}`: boxes in page px, `--until` judged on every frame, `key` the element's first 80 characters without clock-drawn text, `kind` the part of `data-seg-id` after its last `:` (or `live-block`, `live-prompt`). The checks' page side is in `scripts/ui-page/*.mjs`, with `node --test` cases each check must fail; a new check adds one there. An element the page draws from the wall clock (the sidebar's relative time, the date picker's month and today) carries `data-clock`, so `snap --still` and the rows leave it out; the sidebar's Today/Week/Month filter and the status dots are not text and stay unmarked.

## Brainstorming the UI

When the question is where a control should go or how a screen should look, start from what the user sees, not from the components:

1. `scripts/agent-app.sh start` and `scripts/ui snap` every screen the question touches, also at a narrow width (`scripts/ui resize 700 600`). Look at what is near the spot, what is crowded, what lines up.
2. Read code only for what a screenshot can't tell you: states you can't reach (errors, hover-only controls) and what each option would cost to build.
3. Show options as live tweaks: edit the CSS/JSX (it hot-reloads), snap, and give the user the screenshot paths side by side, one per option, instead of describing them.
4. Revert the tweaks (`git checkout -- <files>`) unless the user picks one to build, and `stop` the copy.

## The loop

1. `scripts/agent-app.sh start` (or `restart` after Rust edits), then `scripts/ui logs --clear`.
2. Walk the feature the way the user would: every new control, the empty/loading/error states you can reach, and one neighbouring feature it could break.
3. After each step, `scripts/ui snap` and **look at the PNG**: layout, overflow, clipping, alignment, light text on light ground. Check `scripts/ui logs` for errors.
4. Fix, re-run, repeat until clean. A blank screen or a render loop shows up here, not in vitest.
5. Save the walk as a proof (below), then run `make proofs`: every proof replays on a fresh copy over its own fixture sandbox, so a change that broke a neighbouring feature fails here instead of in the user's hands.
6. Close the pass with the report the user gets ("Hand off to the user"): 1–3 final screenshots (normal + narrow width, or before/after), then **Verified mechanically** (what you exercised, what you fixed, the proofs you added, the `make test` and `make proofs` results) and **What only the user can check**: only what the copy cannot reach (native menus and dialogs, real hover styling, multi-monitor, a macOS desktop seam the change touches), usually empty.

## Proofs

A proof is the walk from step 2 kept as a script, so nobody has to rediscover how to reach a feature or what shows that it works. `scripts/proofs/<feature>.sh` drives the copy with `scripts/ui` and exits non-zero when the feature is not so. Its header says what it proves and names the fixtures that write its sessions, `# fixture:` for Claude Code sessions and `# agy-fixture:` for Agy ones (either, both or neither; with both, a blank line after the `# Proof:` line keeps the header within the comment check's two lines in a row):

```sh
#!/usr/bin/env bash
# Proof: a fork of a fork names its direct parent in the sidebar and in its transcript, whose button opens that parent.
# fixture: scripts/fork-fixture.sh
set -euo pipefail
scripts/ui focus
scripts/ui wait '[data-session-id="…"]' --timeout 10
[[ "$(scripts/ui js "document.querySelector('[data-session-id=\"…\"]').innerText")" == *"⮌ from B: and how would you fix it?"* ]]
```

- `scripts/prove [name …]` (all of them by default, `make proofs`) gives each proof a new, empty Claude config dir and Agy root, and a copy on an empty config dir and web store, runs each fixture command on its own (`# fixture:` on the config dir, `# agy-fixture:` on the Agy root, as `<cmd> <dir>`; without its line a root stays empty), and restarts the copy with `--sandbox` and `--agy-sandbox` on them. After each proof it runs `scripts/sandbox-cleanup` on the config dir when that script exists. A proof never sees the real `~/.claude` or the real Agy root. It fails a proof that exits non-zero (the log names the line and command that failed), that leaves a console error or warning in any open window, or whose last screen fails `check interactive` or `check layout` in any open window ("Checks on every proof"), so a proof needn't check a second window itself. It saves a final screenshot and log per proof under the copy's state dir (`proofs/`), copies a failed run's pair to `proofs/failed/<name>-<UTC time>.*` so a rerun can't overwrite the evidence of a flake, prints PASS/FAIL per proof, and stops the copy, so finish any interactive session first.
- The proof gets `PROOF_SANDBOX` (that config dir: append session lines there, as `scripts/status-fixture.sh KEY KIND` does), `PROOF_AGY_SANDBOX` (that Agy root) and `PROOF_AGY_HOME` (the home holding it, which the copy starts `agy` under).
- The chat pane is off by default (Settings → Chat pane (experimental), `sessions.chatPaneEnabled`). A proof that drives it puts `# config: {"sessions":{"chatPaneEnabled":true}}` in its header: `scripts/prove` starts the copy with `--config` on that JSON (its `config.json`, serde filling the rest) and exports it as `PROOF_CONFIG`, which a proof that restarts the copy itself passes back as `--config "$PROOF_CONFIG"`. `scripts/state up` and `scripts/pane` start it on.
- Fixtures: `scripts/fork-fixture.sh` (a fork family with long sessions), `scripts/status-fixture.sh` (sessions a proof brings to life line by line), `scripts/agy-fixture.sh` (an Agy root: a session with every step shape, a fork of it, a plain one, an empty one, and a subagent conversation and a Desktop App row that must stay hidden). Write a new one, or extend one, rather than building state by clicking.
- Reuse an existing `scripts/*-fixture.sh` (read their usage lines) before writing a new one; extend the closest instead of adding a near-copy.
- Assert what the user would see after real clicks and keys: `scripts/ui wait 'text=…' --timeout 5` or a CSS selector, `scripts/ui until '<expr>'` for a state that settles a frame later, `scripts/ui js` with a `[[ … ]]` test for the rest. A poller-driven change (status dots) needs up to one 3 s tick: wait with `--timeout 8`, and assert something stays away with `expect_exit 1 scripts/ui wait … --timeout 8` (`source scripts/proofs/lib/expect.sh`): `set -e` ignores a negated command, so `! cmd` checks nothing, and `scripts/check` refuses one.
- Never sleep. A proof that cannot be made reliable is a harness gap: fix `scripts/ui` or the bridge. When ordering matters, say it in the data (`scripts/status-fixture.sh … reply 2` stamps a line two seconds on) instead of waiting for the clock. `frames --for` is the driver's only wait on the clock, for looking; proofs use `--until`.
- `scripts/prove` exports `FAKE_CLAUDE_CLOCK` (a fixed instant) to the copy, so the stand-in writes the same times on every run; a proof that needs the wall clock puts `# clock: wall` in its header.
- `scripts/prove` exports `CM_CLAUDE_BIN` as `scripts/fake-claude`, a stand-in that speaks claude's stream-json protocol and appends real-shaped lines to the session file. In the agent copy a chat (the composer) runs it, and refuses to start without it; the Terminal tab runs it too, where it prints one line and waits. A proof can therefore send prompts and open the Terminal tab. Its scenarios are picked by the prompt's first word (`ask`, `hold`, `/context`, `fail`, `crash`, anything else echoes); see its header.
- Outside `scripts/prove`, start the copy with `CM_CLAUDE_BIN="$PWD/scripts/fake-claude" scripts/agent-app.sh restart --sandbox DIR --config '{"sessions":{"chatPaneEnabled":true}}'` to drive a chat by hand. Without it the copy refuses to start Claude Code, in the composer and the Terminal tab alike; the real `claude` runs only in the lane.
- A Claude Code session's Terminal tab in a proof runs `CM_CLAUDE_BIN` when one is set, and otherwise shows the copy's refusal (`scripts/proofs/harness-sandbox.sh`); a proof never runs the real `claude`. An Agy one is fine with Settings' binary set to `scripts/fake-agy`, which stands in for `agy` under `PROOF_AGY_HOME` (the proof's Agy root is that home's `.gemini/antigravity-cli`): it makes a conversation on the first line typed and logs it as `agy` does (`scripts/proofs/agy-terminal.sh`).
- One proof per user-facing feature, linked from its `FEATURES.md` entry (`Proof: scripts/proofs/<feature>.sh`). A bug fix adds the case that would have caught it to the feature's proof, and you show it fails without the fix: plant the bug, `scripts/prove <name>` fails, restore.

## Chat

The chat pane has one command per state, a walk of the whole pane, and checks that fail on what a walk misses.

- **Start:** `scripts/state up` restarts this checkout's copy ready for states: the stand-in, the clock `scripts/prove` and `scripts/pane` give it (without it a session reads "duration 585h" and its times come from the wall clock), a fresh sandbox written by `scripts/proofs/lib/states-fixture.sh` and `scripts/agy-fixture.sh` at the path `scripts/pane` uses, and the window at 1400x900, where `scripts/pane` reaches states (the copy opens at 1200x768). A state held there looks as it does on a sheet. `scripts/state down` stops the copy.
- **Reach a state:** `scripts/state list` names every state with what the pane shows in it and what `release` does to move it on (answers First option, clicks Allow, finishes the turn, clears the composer, or nothing). `scripts/state NAME` drives the copy there, waits until the stand-in is held and the pane shows it, prints the session id and leaves it held; `scripts/state release NAME` moves it on. A state whose scenario is not built yet exits 2 naming it; `starting` and `failed-to-start` are reached once per copy (`scripts/state up` again). A proof sources `scripts/chat-states.sh` for `state_reach` and `state_release`; `scripts/state --help` says the rest.
- **`scripts/state` and `scripts/pane` exclude each other:** `scripts/pane` restarts the copy on its own fresh sandbox and stops it at the end, so a state held by hand is gone. Release it, run `scripts/pane`, and `scripts/state up` again after.
- **Hold any point of a turn:** hold words in a prompt (`hold=text`, `hold=running:2`, `hold=@12`) stop the stand-in there; `scripts/hold wait NAME`, `scripts/hold release NAME|all` and `scripts/hold at` follow and move it (`scripts/hold --help`).
- **The whole pane:** `scripts/pane` starts the copy on a fresh sandbox and reaches each state at the widest size, then captures it widest to narrowest (1400x900, 1000x520, 700x600): `<W>x<H>/<state>.png` and `<state>.rows.json` (every row the transcript draws, with `inview` and its box in the transcript's content), `scripts/ui check covered`, and `chat_check_no_raw_json` where a tool call's input is still streaming (a live block). It prints its sheets, `screenshots/pane/<walk>/sheet-<W>-<page>.png`, nine states a page with each one's known faults, new faults and checks that could not run written under it; open every page and look. `--states 'question-*,queued-one'` narrows it, `--sizes` (2000x1100 too) and `--modes all` (Compact, and the Wide reading column) widen it. A walk's directory is `<key>.<selection>`: the key names the tree of `crates/`, `Cargo.toml` and `Cargo.lock` and a digest of `scripts/` (a dirty tree's ends `-dirty-<time>`; only the newest three are kept), the selection its states, sizes and modes, so a narrow walk never replaces a full one. It exits 1 when a state failed; a state whose scenario is not built yet is listed and skipped.
- **Against a base:** `scripts/pane --base REF` (for a piece, the commit it branched from) stops this copy, then walks REF in a worktree at `<copy state dir>/base`, its `crates/` built and driven by this checkout's `scripts/`, and removes that worktree afterwards (`--keep-base` keeps it for the next base walk; `scripts/pane --clean-base` removes it). REF needs `harness-main`'s bridge: `scripts/pane` checks REF first and refuses one without it before walking anything, exit 2, "--base REF lacks harness-main's bridge", so trying is the check. A clean base walk that finished is reused for the same selection. The comparison is `screenshots/pane/<base walk>..<head walk>/`, named by the two walks' directories (`<key>.<selection>`, not commits); its `comparison.json` lists the changed, unchanged and one-sided captures, and when something changed `sheet-<W>.png` shows each changed region of a state as before and after crops, outlined, with the row changes inside it written under it ("no row changed here" for a change outside the transcript or of colour only). With nothing changed it holds only `comparison.json` and `scripts/pane` prints `changed: 0`. `scripts/pane compare A B` compares any two walks, as two runs of one commit should show nothing changed.
- **Checks:** `source scripts/proofs/lib/chat-checks.sh`. `chat_check_reload SESSION`, with SESSION open and its turn ended, fails when a row of the transcript sits elsewhere in its content, or its view's pixels differ, after a page reload and reselect; `chat_check_no_raw_json` fails on a live `data-chat-block="tool"` block whose input reads as JSON, and exits 2 when none is drawn: it judges a call whose input is still streaming (`input-bash`, `input-edit`, `input-write-300`), not one already settled into the transcript (`tool-running`). With `scripts/ui check covered|still|pinned`, each exits 0, 1 with a line per fault, or 2 when it could not judge. Call `covered` in every state a change draws, `still` and `pinned` across a step that adds or settles a block, and `chat_check_reload` after a turn your change draws.
- **Known faults:** `scripts/proofs/lib/known-faults` lists the faults the pane has today, ``STATE[+MODE][@WxH] CHECK PIECE [kept] `NEEDLE` WHAT``; a line without `+MODE` holds in every mode and one without `@WxH` at every size. A `kept` fault is one the user chose: it passes whether it shows or not. A check's fault line holding the needle (for `covered`, the control as the check names it) is that fault, any other line is new. `scripts/pane` marks faults known or new; in a proof, `chat_expect STATE[@WxH] CHECK CMD…` passes when every fault line is listed and every listed fault still shows, so a new fault fails it, and the piece that fixes one removes its line.
- **Judge a check by hand:** resize first, to a size known-faults names (`scripts/ui resize 700 600`; sizes here and in known-faults are the outer window's, so the page is shorter by the title bar), then `bash scripts/proofs/lib/chat-checks.sh expect STATE@700x600 covered` (the check's name as known-faults writes it: `covered`, `chat_check_no_raw_json`, or `chat_check_reload SESSION`) runs the check on the copy as it is and judges it as `chat_expect` does: silent and 0 when clean, one "known fault" line per listed fault and 0, the new faults and 1 when one is not listed, and 2 passed through when the check could not judge. For a state at every size with nothing to set up, `scripts/pane --states STATE --sizes 700x600` judges it the same way and leaves its sheet.
- **The proof:** `scripts/proofs/chat-harness.sh` reaches and releases every state whose scenario is built (it skips the rest), and in each runs, through `chat_expect`, `covered` at the three sizes, `chat_check_no_raw_json` where a tool call's input is streaming and `chat_check_reload` where known-faults lists it; it passes `chat_check_reload` on `stopped-mid-text`, `chat_check_no_raw_json` on `input-bash` once its input reads as a command, and checks a paste and a drop reach the composer and a copy without `CM_CLAUDE_BIN` refuses a chat. It does not run `still` or `pinned`.
- **Timing:** the stand-in has no pace. What depends on how fast the real `claude` streams (a scroll racing a card, a block settling) is checked in the lane, `--real-claude`, and the lifecycle of the real CLIs in `make smoke-real`.
- **A message the stand-in does not speak yet:** record it first: a scenario file in `crates/app/src/chat/testdata/scenarios/`, then `scripts/record <name>` in the lane, then teach the stand-in from the recording.

## Hand off to the user

The hand-off is the report from step 6 of the loop: the user reviews the screenshots and replies "merge" or what is off, then uses the change in the real app. Backend-only changes report test results without screenshots.

- When the change touches a macOS desktop seam (`/Applications` bundle launch incl. launchd `PATH` and Dock icon, Spaces/focus, the real system clipboard, opening Zed or a browser), **What only the user can check** gets exactly one real-app line for `make dev` / `make install`. A change that only shows on the user's own data gets one `make dev` line the same way.

### Guided check (rare)

Only for a flow that writes real data (permanent delete, mutating `~/.claude/settings.json`) or auth/login, or when the user asks for one. The user runs a visible dev window on a sandbox (`${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager/guided`, holding `claude/`, `agy/` and `app/`, and naming the window's own WebKit data store in `store`), so their real sessions, config and web storage are never touched. You prepare it; they run it at their own pace. One guided test at a time.

1. `scripts/guided.sh reset`, which also names a new web store, so no localStorage or draft from an earlier hand-off is in the window. If it refuses (exit 2), it names the worktree that holds the sandbox: tell the user which one and stop.
2. Prepare the sandbox: `scripts/guided.sh copy <session-id> [--cwd DIR]` for each real session the test needs, Claude Code or Agy (a standing permission; name those sessions in the message), hand-write small sessions for exact cases (`scripts/fork-fixture.sh <sandbox>/claude` writes a family of forked sessions, `scripts/agy-fixture.sh <sandbox>/agy` an Agy root), and `scripts/guided.sh settings '<json>'` for app settings.
3. Send ONE message: the exact command `make -C <this worktree's absolute path> dev-guided` (absolute: their terminal is rarely in the repo root) and a self-paced checklist of 2–3 bullets ("do X; you should see Y") that they answer once with "merge" or "X is off". Never run it yourself, as with `make dev`. The first run asks for a one-time `claude auth login` into the sandbox; launching never wipes anything.
4. When they reply, `scripts/ui --guided snap` once if the answer needs a look at their window; never between their steps.
5. On "X is off": fix it, then `scripts/guided.sh reset` and re-prepare only if the setup changed (say so); for Rust changes ask for ⌘⇧R, which rebuilds and keeps the sandbox. After any `reset` while their window is open, also ask for ⌘⇧R (or a relaunch): the running app still holds the old config and session state and would write it back; the relaunched one opens on the reset's new web store. Send one updated checklist.
6. When done, or when abandoning the guided check early, `scripts/guided.sh release`.
