#!/usr/bin/env bash
# Proof: the composer under a session's transcript sends a prompt that lands once in the transcript, streams a held reply with Stop and the running dot, interrupts on Esc, answers a question from the keyboard, queues a prompt sent mid-turn under the reply, leaves a draft in the box with the keys when a question arrives, refuses /clear and shows a crashed host's stderr.
# fixture: scripts/chat-fixture.sh
# config: {"sessions":{"chatPaneEnabled":true}}
set -euo pipefail

sid=$(python3 -I -c 'import uuid; print(uuid.uuid5(uuid.UUID("7d2e4b91-3c5a-4f08-8e6d-1b1b1b1b1b1b"), "session"))')
row="[data-session-id=\"$sid\"]"
box='[data-chat-composer] textarea'
running='span[title="Claude is working in this session"]'
# The poller reads the host's state every 3 s.
tick=8
# Reply segments that say TEXT outside the live area: what the transcript proper shows.
settled() { printf '[...document.querySelectorAll("[data-seg-id$=\\":assistant-text\\"]")].filter((e) => !e.closest("[data-chat-live]") && e.innerText.includes(%s)).length' "$1"; }
live_empty='!document.querySelector("[data-chat-prompt][data-chat-live], [data-chat-block][data-chat-live]")'
# A card takes Enter and clicks once its first half second is over.
card_ready() { scripts/ui until '(() => { const c = document.querySelector("[data-chat-question]"); return !!c && performance.now() >= Number(c.dataset.readyAt); })()' --timeout 5; }
send() { scripts/ui click "$box"; scripts/ui type "$1"; scripts/ui key Enter; }

scripts/ui focus
scripts/ui click "$row"
scripts/ui wait 'text=It browses and drives Claude Code sessions.' --timeout 10
scripts/ui wait "$box" --timeout 5

# A prompt streams back and moves into the transcript: once, with nothing left over in the live area.
send 'hello there'
scripts/ui until "$(settled '"Echo: hello there"') >= 1 && $live_empty" --timeout 10
[[ "$(scripts/ui js '[...document.querySelectorAll("[data-seg-id$=\":user-text\"], [data-chat-prompt]")].filter((e) => e.innerText.includes("hello there")).length')" == 1 ]]
[[ "$(scripts/ui js "$(settled '"Echo: hello there"')")" == 1 ]]

# A held reply streams into the live area with Stop showing and the sidebar dot running; Esc ends the turn.
send 'hold the line'
scripts/ui until '[...document.querySelectorAll("[data-chat-block][data-chat-live]")].some((b) => b.innerText.includes("Holding on: hold the line"))' --timeout 10
scripts/ui wait '[data-chat-stop]' --timeout 5
scripts/ui wait "$row $running" --timeout $tick
scripts/ui click "$box"
scripts/ui key Escape
scripts/ui wait '[data-chat-stop]' --gone --timeout 5
scripts/ui wait '[data-chat-send]' --timeout 5
scripts/ui until "$live_empty" --timeout 5

# A question is answered from the keyboard: the second option, by ↓ and Enter in the box.
send 'ask me'
scripts/ui wait '[data-chat-question]' --timeout 10
[[ "$(scripts/ui js 'document.querySelectorAll("[data-chat-question] [data-chat-option]").length')" -ge 2 ]]
card_ready
scripts/ui key ArrowDown
scripts/ui key Enter
scripts/ui wait '[data-chat-question]' --gone --timeout 5
scripts/ui until "$(settled '"You picked Second option."') >= 1" --timeout 10

# A prompt sent mid-turn waits in the dock's queue under the reply. A question that arrives while a draft is being
# typed leaves the keys with the draft, and the reader stays at the bottom when its card takes room.
scripts/ui resize 1000 520
send 'hold again'
scripts/ui wait '[data-chat-block][data-chat-live]' --timeout 10
send 'ask later'
scripts/ui until '(() => { const b = document.querySelector("[data-chat-block][data-chat-live]"), q = [...document.querySelectorAll("[data-chat-queued]")].find((e) => e.innerText.includes("ask later")); return !!b && !!q; })()' --timeout 5
scripts/ui click "$box"
scripts/ui type 'a draft'
scripts/ui key Escape
scripts/ui wait '[data-chat-question]' --timeout 10
[[ "$(scripts/ui js 'document.activeElement === document.querySelector("[data-chat-composer] textarea") && document.activeElement.value')" == 'a draft' ]]
[[ "$(scripts/ui js 'document.querySelector("[data-chat-role]").dataset.chatRole')" == answer ]]
scripts/ui until '(() => { const s = document.querySelector(".no-native-scrollbar.overflow-y-auto"); return s.scrollHeight > s.clientHeight + 40 && s.scrollHeight - s.scrollTop - s.clientHeight < 4; })()' --timeout 5
card_ready
scripts/ui click '[data-chat-question] [data-chat-option]'
scripts/ui wait '[data-chat-question]' --gone --timeout 5
scripts/ui until "$(settled '"You picked First option."') >= 1" --timeout 10
[[ "$(scripts/ui js 'document.querySelector("[data-chat-composer] textarea").value')" == 'a draft' ]]
scripts/ui click "$box"
scripts/ui key cmd+a
scripts/ui key Backspace
scripts/ui resize 1400 900

# /clear is refused in the composer, not sent.
send '/clear'
scripts/ui wait '[data-chat-refusal]' --timeout 5
[[ "$(scripts/ui js 'document.querySelector("[data-chat-refusal]").innerText')" == *"/clear isn't available here: use + Claude to start a new session."* ]]
[[ "$(scripts/ui js 'document.querySelectorAll("[data-chat-prompt][data-chat-live]").length')" == 0 ]]
scripts/ui click "$box"
scripts/ui key cmd+a
scripts/ui key Backspace

# A host that dies mid-turn shows its stderr.
send 'crash now'
scripts/ui wait '[data-chat-error]' --timeout 10
scripts/ui until 'document.querySelector("[data-chat-error]").innerText.includes("fake-claude: crashed mid-turn on purpose")' --timeout 5
