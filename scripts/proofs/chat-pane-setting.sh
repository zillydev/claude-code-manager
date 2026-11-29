#!/usr/bin/env bash
# Proof: the chat pane is off by default: a Claude Code session's Manager view has no composer and calls no chat_* command, and + New opens the Terminal tab running claude; switched on in Settings, the open session gets the composer, which sends through a chat host, and + New opens the composer's start screen; switched off again, the composer goes at once.
# fixture: scripts/chat-fixture.sh
set -euo pipefail
source scripts/proofs/lib/expect.sh

sid=$(python3 -I -c 'import uuid; print(uuid.uuid5(uuid.UUID("7d2e4b91-3c5a-4f08-8e6d-1b1b1b1b1b1b"), "session"))')
row="[data-session-id=\"$sid\"]"
box='[data-chat-composer] textarea'
label='Chat pane (experimental)'
saved='(await window.__TAURI__.core.invoke("get_config")).sessions.chatPaneEnabled'
work="$(dirname "$PROOF_SANDBOX")/chat-work"
terminal_shows() { printf '[...document.querySelectorAll(".xterm-rows")].some((r) => r.offsetParent && r.innerText.includes(%s))' "$1"; }
chat_calls() { scripts/ui js 'window.__chatCalls.length'; }
toggle() {
  scripts/ui click 'button[title^="Settings"]'
  scripts/ui wait "text=$label" --timeout 5
  # The dialog scrolls inside the window, and the driver scrolls only what the window clips.
  scripts/ui js "[...document.querySelectorAll('span')].find((s) => s.textContent === '$label')?.scrollIntoView({block: 'center'})" >/dev/null
  scripts/ui click "text=$label"
  scripts/ui until "$saved === $1" --timeout 5
  scripts/ui key Escape
  scripts/ui wait "text=$label" --gone --timeout 5
}
new_claude() {
  scripts/ui click '[title="New Claude Code session"]'
  scripts/ui click 'input[placeholder^="paste a directory"]'
  scripts/ui type "$work"
  scripts/ui click 'text=Create'
}

scripts/ui focus
# Every command the page sends is a fetch of ipc://localhost/<command> (invoke itself is read-only); the on leg below
# shows this spy sees chat_send, so its count of 0 while off means something.
scripts/ui js --body 'window.__chatCalls = []; const real = window.fetch; window.fetch = (u, ...rest) => { const m = /^ipc:\/\/localhost\/(chat_\w+)/.exec(String(u instanceof Request ? u.url : u)); if (m) window.__chatCalls.push(m[1]); return real(u, ...rest); }; return true' >/dev/null
[[ "$(scripts/ui js --body "return $saved")" == false ]]

# Off: the session reads as a transcript with no composer under it, and nothing asks for a chat host.
scripts/ui click "$row"
scripts/ui wait '[data-seg-id]' --timeout 10
expect_exit 1 scripts/ui wait "$box" --timeout 3
[[ "$(scripts/ui js 'document.querySelectorAll("[data-chat-composer], [data-chat-blocked]").length')" == 0 ]]

# Off: + New opens the Terminal tab, which starts claude; no start screen is drawn.
new_claude
scripts/ui until "$(terminal_shows '"fake-claude terminal: session"')" --timeout 10
[[ "$(scripts/ui js 'document.querySelectorAll("[data-new-session]").length')" == 0 ]]
[[ "$(chat_calls)" == 0 ]]

# On: the open session gets its composer, which sends through a chat host.
scripts/ui key cmd+1
scripts/ui click "$row"
toggle true
scripts/ui click 'text=Manager'
scripts/ui wait "$box" --timeout 10
scripts/ui click "$box"
scripts/ui type 'hello there'
scripts/ui key Enter
scripts/ui wait 'text=Echo: hello there' --timeout 10
scripts/ui until 'window.__chatCalls.includes("chat_send")' --timeout 5

# On: + New opens the composer's start screen in the Manager view.
new_claude
scripts/ui wait '[data-new-session]' --timeout 8
scripts/ui wait "$box" --timeout 5

# Off again: the composer goes without a restart.
scripts/ui click "$row"
scripts/ui wait "$box" --timeout 10
toggle false
scripts/ui wait "$box" --gone --timeout 5
