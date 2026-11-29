#!/usr/bin/env bash
# Proof: a session is hosted by chat or by the terminal, never both: the Terminal tab of a chat-hosted session offers to take it over and does, the composer then offers to take it back and does; and a new session starts from the composer with its first message.
# fixture: scripts/chat-fixture.sh
# config: {"sessions":{"chatPaneEnabled":true}}
set -euo pipefail

sid=$(python3 -I -c 'import uuid; print(uuid.uuid5(uuid.UUID("7d2e4b91-3c5a-4f08-8e6d-1b1b1b1b1b1b"), "session"))')
row="[data-session-id=\"$sid\"]"
box='[data-chat-composer] textarea'
settled() { printf '[...document.querySelectorAll("[data-seg-id$=\\":assistant-text\\"]")].filter((e) => !e.closest("[data-chat-live]") && e.innerText.includes(%s)).length' "$1"; }
send() { scripts/ui click "$box"; scripts/ui type "$1"; scripts/ui key Enter; }
# The open session's host as the poller last reported it (every 3 s).
hosted_by() { scripts/ui until "document.querySelector('main').dataset.host === '$1'" --timeout 8; }
terminal_shows() { printf '[...document.querySelectorAll(".xterm-rows")].some((r) => r.innerText.includes(%s))' "$1"; }

scripts/ui focus
scripts/ui click "$row"
scripts/ui wait "$box" --timeout 10

# Chat hosts the session once a prompt is sent.
send 'hello there'
scripts/ui until "$(settled '"Echo: hello there"') >= 1" --timeout 10
hosted_by chat

# Its Terminal tab starts nothing by itself, and takes the session over when asked.
scripts/ui click 'text=Terminal'
scripts/ui wait 'text=This session is live in chat in this window.' --timeout 5
[[ "$(scripts/ui js "$(terminal_shows '"fake-claude terminal"')")" == false ]]
scripts/ui click 'text=Open here instead'
scripts/ui until "$(terminal_shows "\"fake-claude terminal: session $sid\"")" --timeout 10
hosted_by terminal

# The composer of a terminal-hosted session sends nothing; it takes the session back when asked.
scripts/ui click 'text=Manager'
scripts/ui wait '[data-chat-blocked]' --timeout 5
[[ "$(scripts/ui js 'document.querySelectorAll("[data-chat-composer] textarea").length')" == 0 ]]
scripts/ui click 'text=Chat here instead'
scripts/ui wait "$box" --timeout 8
send 'back in chat'
scripts/ui until "$(settled '"Echo: back in chat"') >= 1" --timeout 10
hosted_by chat

# A new session opens on the composer and starts with its first message.
work="$(dirname "$PROOF_SANDBOX")/chat-work"
scripts/ui click 'text=+ Claude'
scripts/ui click 'input[placeholder^="paste a directory"]'
scripts/ui type "$work"
scripts/ui click 'text=Create'
scripts/ui wait '[data-new-session]' --timeout 8
# Once the first reply draws, the pane never blanks to "Loading session…" while the session's file opens.
scripts/ui js --body 'window.__loadingSeen = false; window.__loadingWatch = new MutationObserver(() => { if (document.body.innerText.includes("Loading session…")) window.__loadingSeen = true; }); window.__loadingWatch.observe(document.body, { childList: true, subtree: true, characterData: true }); return true' >/dev/null
send 'first words'
scripts/ui until "$(settled '"Echo: first words"') >= 1" --timeout 15
scripts/ui wait '[data-new-session]' --gone --timeout 5
[[ "$(scripts/ui js --body 'window.__loadingWatch.disconnect(); return window.__loadingSeen')" == false ]]
[[ "$(scripts/ui js '[...document.querySelectorAll("[data-seg-id$=\":user-text\"], [data-chat-prompt]")].filter((e) => e.innerText.includes("first words")).length')" == 1 ]]
