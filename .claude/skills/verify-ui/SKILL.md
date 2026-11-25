---
name: verify-ui
description: Use before handing any claude-manager change to the user for verification, whenever you need to see or click the real app UI, and whenever the user asks to brainstorm or discuss how the UI looks or should look (button placement, layout, a redesign): look at the screens before reading components. Starts a hidden copy of the app (scripts/agent-app.sh) and drives it with scripts/ui — screenshots, DOM, clicks, typing, console errors — without touching the user's own window or focus.
---

# Verify a change in the real app

The user does only the final check. Before you stop and ask for it, exercise the change yourself in the hidden agent copy of the app and fix what you find.

## The agent app

`scripts/agent-app.sh start` builds the debug binary and launches it with `CM_AGENT=1` (see `crates/app/src/agent_bridge.rs`):

- never activates, no Dock icon, its window is fully transparent, ignores the mouse and sits behind every window, so it never steals focus or moves the user's Space;
- runs its own Vite server from **this checkout**, so frontend edits hot-reload into it;
- uses a throwaway config dir (`/tmp/ccm-agent-<hash>/config`), so the user's config, bookmarks, session meta and status file are untouched.

Without `--sandbox` it reads the user's real `~/.claude` and Agy (`~/.gemini/antigravity-cli`) sessions. Treat them as read-only: never press delete, fork, rename or anything that writes a session file.

The copy starts Claude Code only with `CM_CLAUDE_BIN` and a sandbox, or in the lane; nothing else starts. A Claude Code Terminal tab runs `CM_CLAUDE_BIN`, and only when `CLAUDE_CONFIG_DIR` is a sandbox (`agent_bridge::claude_sandbox`: an absolute path, not the real `~/.claude`, neither inside nor around it, links resolved, no entry leading into it; the real one is found from the account, not `$HOME`), which the tab's process gets resolved. Without `CM_CLAUDE_BIN` the tab says so where claude would have run. `agent-app.sh` accepts no `CM_CLAUDE_BIN` but this checkout's `scripts/fake-claude`, refuses a `--sandbox` on the agents' or the guided sandbox, and makes every directory flag absolute; the real `claude` runs only in the lane (below), and `scripts/claude-tap` only with `--real-claude --tap`. As a backstop the agent copy refuses delete and fork (`agent_bridge::refuse_in_agent_for`) unless that provider's store is a sandbox (`--sandbox`, `--agy-sandbox`) apart from the real one and the target is inside it, showing an error instead; guard any new command that writes a session store the same way. A command that opens another app on the user's screen goes through `agent_bridge::outside_effect`, which the copy records for `scripts/ui effects` instead of doing.

| command | when |
|---|---|
| `scripts/agent-app.sh start` | once; a no-op when already running (with flags it refuses then: `restart` sets a running copy's sandbox or lane) |
| `scripts/agent-app.sh restart` | after any Rust change (frontend changes hot-reload) |
| `scripts/agent-app.sh restart --sandbox DIR --agy-sandbox DIR` (also `start`; either flag alone works) | run on a sandbox Claude config dir (`CLAUDE_CONFIG_DIR`) and a sandbox Agy root (`CCM_AGY_ROOT`), e.g. from `scripts/guided.sh`, instead of the real `~/.claude` and `~/.gemini/antigravity-cli`. With one flag the other provider gets an empty root, so a sandboxed copy never shows real sessions |
| `… --agy-home HOME` | the home the copy may start `agy` under (`CCM_AGY_HOME`); without it the terminal refuses `agy`, which writes to `$HOME`. Put the Agy sandbox at `HOME/.gemini/antigravity-cli` so what it writes is what the copy lists |
| `scripts/agent-app.sh restart --real-claude [--tap]` | the lane: the installed `claude` (or `scripts/claude-tap` with `--tap`) in the copy's Terminal tabs, on Haiku, on the agents' sandbox. For what only the real CLI can answer |
| `scripts/agent-app.sh stop` | when done; runs `scripts/sandbox-cleanup` on the copy's Claude sandbox when that script exists, and releases the lane |
| `scripts/agent-app.sh logs [n]` | backend stderr, panics |
| `scripts/agent-app.sh paths` | the copy's state and config dirs |

Never run `make dev` yourself — that launches the user's own window.

### The lane

The agents' sandbox (`scripts/real-claude.sh path`: `${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager/agents/claude`) is a Claude config dir the user logged in once. Never move it or touch its login. `--real-claude` claims it (`scripts/real-claude.sh claim`), refuses unless it is logged in, sets its `settings.json` to `{"model": "haiku"}`, and starts the copy on it with `CM_CLAUDE_BIN` set to the real `claude`, not the `claude-tracked` wrapper. One worktree holds it at a time: `scripts/real-claude.sh status` names the holder and says `login=yes|no`. A claim is live while the holder's copy runs on that sandbox or the process that claimed it (a recording) still runs; otherwise it is stale and the next claim takes it. `stop`, or a restart without `--real-claude`, releases a claim whose claimer has ended, and a lane start that fails gives its claim back; `scripts/real-claude.sh reset` empties its `projects/` and keeps the login.

The lane runs a session only when its cwd is under the copy's state dir (`$(scripts/agent-app.sh paths | sed -n 's/^state=//p')`): with every permission skipped, a session elsewhere would take that folder's project settings and hooks. `scripts/lane-fixture.sh` writes such a session into the agents' sandbox and prints its id and cwd; `+ Claude` with a folder you made there starts a new one. The TUI asks to trust each new folder (`ArrowDown`, `Enter`), and may ask for a theme or accept the bypass-permissions warning first; answer with `scripts/ui key`. Read the TUI with the `.xterm-rows` text, as `scripts/proofs/agy-terminal.sh` does.

### Parallel sessions

Each worktree runs its own copy: the state dir, socket, Vite port and build all follow the checkout path, so a worktree's `scripts/ui` only ever drives that worktree's copy, even while other sessions build or drive theirs. A fresh worktree's first `start` clones the newest sibling checkout's `target/` and `node_modules` (APFS copy-on-write, no extra disk) and is ready in about 15 s instead of a full cold build. Each running copy holds about 1 GB of memory, so `stop` it when you finish.

## Driving it: `scripts/ui`

Targets are a CSS selector, `text=Label` (innermost visible element with that text) or `X Y` in CSS px.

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
```

Known limits: hover is synthesized in JS (React enter/over handlers run, CSS `:hover` does not), so a button revealed only by CSS hover, like a message's ⋯, can't be clicked: use the row's right-click menu. A real click does set `:hover` on whatever is under it, and it stays there, since the moves that would end it are dropped: assert a hover-dependent state before any real click lands on that element. The window never takes real focus: `scripts/ui focus` sends the page the same event, which is what makes opening a session count as viewing it. Native menus and dialogs are not driven.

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
6. Close the agent-app pass with a short report (not the user hand-off; that is the next section, "Hand off to the user"): what you exercised, what you fixed, the proofs you added and the `make proofs` result, the final screenshot(s), and only what you could not check (native menus, dialogs, real hover styling, multi-monitor).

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

- `scripts/prove [name …]` (all of them by default, `make proofs`) gives each proof a new, empty Claude config dir and Agy root, runs each fixture command on its own (`# fixture:` on the config dir, `# agy-fixture:` on the Agy root, as `<cmd> <dir>`; without its line a root stays empty), and restarts the copy with `--sandbox` and `--agy-sandbox` on them. After each proof it runs `scripts/sandbox-cleanup` on the config dir when that script exists. A proof never sees the real `~/.claude` or the real Agy root. It fails a proof that exits non-zero (the log names the line and command that failed) or that leaves a console error or warning in any open window, so a proof needn't check a second window's console itself. It saves a final screenshot and log per proof under the copy's state dir (`proofs/`), copies a failed run's pair to `proofs/failed/<name>-<UTC time>.*` so a rerun can't overwrite the evidence of a flake, prints PASS/FAIL per proof, and stops the copy, so finish any interactive session first.
- The proof gets `PROOF_SANDBOX` (that config dir: append session lines there, as `scripts/status-fixture.sh KEY KIND` does), `PROOF_AGY_SANDBOX` (that Agy root) and `PROOF_AGY_HOME` (the home holding it, which the copy starts `agy` under).
- Fixtures: `scripts/fork-fixture.sh` (a fork family with long sessions), `scripts/status-fixture.sh` (sessions a proof brings to life line by line), `scripts/agy-fixture.sh` (an Agy root: a session with every step shape, a fork of it, a plain one, an empty one, and a subagent conversation and a Desktop App row that must stay hidden). Write a new one, or extend one, rather than building state by clicking.
- Assert what the user would see after real clicks and keys: `scripts/ui wait 'text=…' --timeout 5` or a CSS selector, `scripts/ui until '<expr>'` for a state that settles a frame later, `scripts/ui js` with a `[[ … ]]` test for the rest. A poller-driven change (status dots) needs up to one 3 s tick: wait with `--timeout 8`, and assert something stays away with `! scripts/ui wait … --timeout 8`.
- Never sleep. A proof that cannot be made reliable is a harness gap: fix `scripts/ui` or the bridge. When ordering matters, say it in the data (`scripts/status-fixture.sh … reply 2` stamps a line two seconds on) instead of waiting for the clock.
- A Claude Code session's Terminal tab in a proof runs `CM_CLAUDE_BIN` when one is set, and otherwise shows the copy's refusal (`scripts/proofs/harness-sandbox.sh`); a proof never runs the real `claude`. An Agy one is fine with Settings' binary set to `scripts/fake-agy`, which stands in for `agy` under `PROOF_AGY_HOME` (the proof's Agy root is that home's `.gemini/antigravity-cli`): it makes a conversation on the first line typed and logs it as `agy` does (`scripts/proofs/agy-terminal.sh`).
- One proof per user-facing feature, linked from its `FEATURES.md` entry (`Proof: scripts/proofs/<feature>.sh`). A bug fix adds the case that would have caught it to the feature's proof, and you show it fails without the fix: plant the bug, `scripts/prove <name>` fails, restore.

## Hand off to the user

After the agent-app pass, the user still checks the feature by hand in a visible dev window on a sandbox (`${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager/guided`, holding `claude/`, `agy/` and `app/`), so their real sessions and config are never touched. You prepare it and walk them through; they run the app. One guided test at a time.

Skip it for backend-only changes (nothing visible to click). When a change only shows on real data, say so and give plain `make dev` steps for the user to run on their own data instead.

1. `scripts/guided.sh reset`. If it refuses (exit 2), it names the worktree that holds the sandbox: tell the user which one and stop.
2. Prepare the sandbox: `scripts/guided.sh copy <session-id> [--cwd DIR]` for each real session the test needs, Claude Code or Agy (a standing permission; name those sessions in the hand-off message), hand-write small sessions for exact cases (`scripts/fork-fixture.sh <sandbox>/claude` writes a family of forked sessions, `scripts/agy-fixture.sh <sandbox>/agy` an Agy root), and `scripts/guided.sh settings '<json>'` for app settings.
3. Tell the user to run exactly `make -C <this worktree's absolute path> dev-guided` (absolute: their terminal is rarely in the repo root) and wait for "it's up". Never run it yourself, as with `make dev`. The first run asks for a one-time `claude auth login` into the sandbox; launching never wipes anything.
4. Walk one step per message ("do X; you should see Y"). After each, `scripts/ui --guided snap` and look at their window before the next step.
5. On a bug: fix it, then `scripts/guided.sh reset` and re-prepare only if the setup changed (say so); for Rust changes ask for ⌘⇧R, which rebuilds and keeps the sandbox. After any `reset` while their window is open, also ask for ⌘⇧R (or a relaunch): the running app still holds the old config and session state and would write it back.
6. When done, or when abandoning the hand-off early, `scripts/guided.sh release`.
