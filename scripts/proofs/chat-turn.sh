#!/usr/bin/env bash
# Proof: a reply reads one way while it streams, once it settles and after a reload: one header over its messages and cards, settling in place; a card from its first byte, opened while live and open once settled; a question asked only in the dock, its row once nothing waits on it; a stop kept as "Stopped by you"; a table never a line of pipes; a reload mid-reply shows what streamed.
# fixture: scripts/proofs/lib/states-fixture.sh
# config: {"sessions":{"chatPaneEnabled":true}}
set -euo pipefail
source scripts/chat-states.sh
source scripts/proofs/lib/chat-checks.sh

scroller='.no-native-scrollbar.overflow-y-auto'
sid_of() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("5c1a7e0d-2b4f-4c8e-9a3d-7e7e7e7e7e7e"), sys.argv[1]))' "$1"; }
js() { python3 -I -c 'import json, sys; print(json.dumps(sys.argv[1]))' "$1"; }
hold() { scripts/hold --sandbox "$PROOF_SANDBOX" "$@"; }
# The bubble of the last prompt saying TEXT, and what is drawn after it.
prompt() { printf '[...document.querySelectorAll("[data-seg-id$=\\":user-text\\"]")].filter((e) => e.innerText.includes(%s)).pop()' "$(js "$1")"; }
after() { printf '((p) => [...document.querySelectorAll(%s)].filter((e) => p && (p.compareDocumentPosition(e) & Node.DOCUMENT_POSITION_FOLLOWING)))(%s)' "$(js "$2")" "$(prompt "$1")"; }
heads_after() { scripts/ui js "$(after "$1" '[data-turn-head]').length"; }
# A row of KIND saying TEXT that the file has handed over: no live mark on it or around it.
settled() { printf '[...document.querySelectorAll("[data-seg-id$=\\":%s\\"]")].some((e) => !e.closest("[data-chat-live], [data-live-block]") && e.innerText.includes(%s))' "$1" "$(js "$2")"; }
idle='!document.querySelector("[data-chat-stop]") && !document.querySelector("[data-chat-prompt][data-chat-live], [data-chat-block][data-chat-live]")'
head_top() { scripts/ui js "((h) => { const s = document.querySelector($(js "$scroller")); return Math.round(h.getBoundingClientRect().top - s.getBoundingClientRect().top + s.scrollTop); })($(after "$1" '[data-turn-head]')[0])"; }

scripts/ui focus
scripts/ui resize 1400 900

# A finished reply of four messages is one turn under one header, and reloads as it streamed.
state_reach reply-settled >/dev/null
sid="$(sid_of reply-settled)"
[[ "$(heads_after 'reply please')" == 1 ]]
chat_check_reload "$sid"

# Held at each block as it settles: one header throughout; each settle moves nothing above it, keeps the reply's
# element and leaves its header where it was.
ask='reply again hold=settle:1,settle:2,settle:3,settle:4,settle:5,settle:6'
scripts/ui click "$_CS_BOX"
scripts/ui type "$ask"
scripts/ui key Enter
hold wait settle:1 --session "$sid" --timeout 30
scripts/ui until "$(settled thinking-summary "I'll read notes.txt first")" --timeout 10
next=("assistant-text Plan: read notes.txt" "tool-name Read" "tool-name Edit" "tool-name Bash" "assistant-text Done: notes.txt now starts")
for k in 1 2 3 4 5; do
  [[ "$(heads_after "$ask")" == 1 ]]
  top="$(head_top "$ask")"
  scripts/ui js "$(after "$ask" '[data-turn-head]')[0].parentElement.__kept = $k"
  kind="${next[$((k - 1))]%% *}"
  text="${next[$((k - 1))]#* }"
  scripts/ui check still --mark '[data-seg-id]' '[data-turn-head]' \
    --during "scripts/hold --sandbox '$PROOF_SANDBOX' release settle:$k --session $sid" \
    --until "$(settled "$kind" "$text")" --timeout 15
  hold wait "settle:$((k + 1))" --session "$sid" --timeout 30
  [[ "$(heads_after "$ask")" == 1 ]]
  [[ "$(scripts/ui js "$(after "$ask" '[data-turn-head]')[0].parentElement.__kept")" == "$k" ]]
  [[ "$(head_top "$ask")" == "$top" ]]
done
hold release settle:6 --session "$sid"
scripts/ui until "$idle" --timeout 15

# A summarized thinking block is the collapsed ∴ line live and settled.
scripts/ui click "$_CS_BOX"
scripts/ui type 'reply thinking hold=thinking'
scripts/ui key Enter
hold wait thinking --session "$sid" --timeout 30
summary='[data-chat-block="thinking"][data-chat-live]'
scripts/ui wait "$summary" --timeout 10
[[ "$(scripts/ui js "document.querySelector($(js "$summary")).closest('[role=button]').getAttribute('aria-expanded')")" == false ]]
[[ "$(scripts/ui js "document.querySelector($(js "$summary")).closest('[role=button]').innerText.includes('∴')")" == true ]]
hold release all --session "$sid"
scripts/ui until "$idle" --timeout 15
[[ "$(scripts/ui js "$(after 'reply thinking hold=thinking' '[data-seg-id$=":thinking-summary"]')[0].closest('[role=button]').getAttribute('aria-expanded')")" == false ]]

# A running call's card, opened, has nothing where its result goes; after the turn it holds the result.
scripts/ui click "$_CS_BOX"
scripts/ui type 'reply bash hold=running:3'
scripts/ui key Enter
hold wait running:3 --session "$sid" --timeout 30
bash_card="$(after 'reply bash hold=running:3' '[data-seg-id$=":tool-name"]').filter((e) => e.innerText.startsWith('Bash')).pop()"
scripts/ui until "!!$bash_card" --timeout 10
scripts/ui js "$bash_card.closest('button').click()"
scripts/ui until "$bash_card.closest('button').innerText.includes('▾')" --timeout 5
[[ "$(scripts/ui js "$bash_card.closest('button').parentElement.innerText.includes('no result')")" == false ]]
hold release all --session "$sid"
scripts/ui until "$idle" --timeout 15
scripts/ui until "/4 \S*notes\.txt/.test($bash_card.closest('button').parentElement.innerText)" --timeout 10

# Mid-Edit the live card is the card it settles into, counting its lines; opened while live, it stays open.
state_reach reply-input-edit >/dev/null
card='[...document.querySelectorAll("[data-chat-block=\"tool\"][data-chat-live]")].find((n) => n.innerText.startsWith("Edit"))'
[[ "$(scripts/ui js "$card.closest('button').innerText.replace(/\\s+/g, ' ')")" =~ ^▾\ Edit:\ .*/notes\.txt\ [0-9]+\ lines…$ ]]
chat_check_no_raw_json
edit_row="$(after 'reply please hold=input:2' '[data-seg-id$=":tool-name"]').filter((e) => e.innerText.startsWith('Edit')).pop()"
scripts/ui js "$edit_row.__kept = true"
state_release reply-input-edit
scripts/ui until "$(settled tool-name Edit) && $idle" --timeout 15
[[ "$(scripts/ui js "$edit_row.__kept === true && $edit_row.closest('button').innerText.includes('▾') && !$edit_row.closest('button').querySelector('[data-tool-streaming]')")" == true ]]

# A table still arriving is never a paragraph of pipes.
state_reach reply-table >/dev/null
[[ "$(scripts/ui js '[...document.querySelectorAll("[data-chat-block=\"text\"][data-chat-live] p")].filter((p) => p.innerText.trim().startsWith("|")).length')" == 0 ]]
state_release reply-table

# The recorded real file reopened: one assistant turn for its reply.
state_reach reopened-real >/dev/null
[[ "$(scripts/ui js '[...document.querySelectorAll("[data-turn-head]")].filter((h) => h.innerText.includes("haiku")).length')" == 1 ]]

# Thinking that draws nothing leaves no header under the prompt.
state_reach thinking >/dev/null
[[ "$(heads_after 'think hold=thinking')" == 0 ]]
state_release thinking

# A question Claude asks in chat is only its card in the dock while the card is up; once its host is gone nothing
# waits on it, and it is its collapsed row again.
state_reach question-one >/dev/null
asked="$(after 'ask one hold=ask' '[data-seg-id$=":tool-name"]').filter((e) => e.innerText.startsWith('AskUserQuestion')).length"
[[ "$(scripts/ui js "$asked")" == 0 ]]
pkill -f -- "fake-claude.*$(sid_of question-one)"
scripts/ui until "!document.querySelector('[data-chat-question]') && $asked === 1" --timeout 15

# Stopped mid-text: the cut text kept, then "Stopped by you"; no marker on the user's side; the same after a reload.
stopped() {
  scripts/ui until "!!document.querySelector('[data-turn-interrupted]')" --timeout 10
  [[ "$(scripts/ui js '[...document.querySelectorAll("[data-turn-interrupted]")].pop().innerText')" == *"Stopped by you" ]]
  [[ "$(scripts/ui js '[...document.querySelectorAll("[data-seg-id$=\":user-text\"]")].some((e) => e.innerText.startsWith("[Request interrupted"))')" == false ]]
  [[ "$(scripts/ui js "$(settled assistant-text 'Echo: w')")" == true ]]
}
state_reach stopped-mid-text >/dev/null
stopped
chat_check_reload "$(sid_of stopped-mid-text)"
stopped

# Stopped while thinking: the line under the prompt, in Claude's column, with no header above it.
state_reach stopped-thinking >/dev/null
line="$(after 'stop while thinking hold=thinking' '[data-turn-interrupted]')[0]"
[[ "$(scripts/ui js "!!$line")" == true ]]
[[ "$(heads_after 'stop while thinking hold=thinking')" == 0 ]]
# Claude's column: its ⎿ starts where a reply's header starts its model.
model_chip='[...document.querySelectorAll("[data-turn-head]")].find((h) => h.innerText.includes("opus")).querySelector(":scope > span")'
[[ "$(scripts/ui js "Math.abs($line.querySelector(':scope > span').getBoundingClientRect().left - $model_chip.getBoundingClientRect().left) < 1")" == true ]]

# A reply whose first block still streams has its effort in its header from that block, and after a reload too.
state_reach text-mid-code >/dev/null
last_head='[...document.querySelectorAll("[data-turn-head]")].pop().innerText.replace(/\s+/g, " ")'
scripts/ui until "$last_head.startsWith('opus-5-5 medium ')" --timeout 10
CS_NAME=text-mid-code CS_SID="$(sid_of text-mid-code)" _cs_reload
CS_NAME=text-mid-code _cs_open "$(sid_of text-mid-code)"
scripts/ui until "!!document.querySelector('[data-chat-live]') && $last_head.startsWith('opus-5-5 medium ')" --timeout 10
state_release text-mid-code
scripts/ui until "$last_head.startsWith('opus-5-5 medium ')" --timeout 10

# Reloaded while compacting: the prompt Claude took stays, though the file holds it only once the compaction ends.
state_reach compacting >/dev/null
CS_NAME=compacting CS_SID="$(sid_of compacting)" _cs_reload
CS_NAME=compacting _cs_open "$(sid_of compacting)"
scripts/ui until "$(_cs_live_prompt 'compact hold=compact') && !!document.querySelector('[data-chat-stop]')" --timeout 10
state_release compacting

# Reloaded mid-reply: the text streamed so far shows once, before the turn ends.
state_reach reloaded-mid-turn >/dev/null
scripts/ui until '[...document.querySelectorAll("[data-seg-id$=\":assistant-text\"]")].filter((e) => e.innerText.includes("Echo: w")).length === 1' --timeout 10
[[ "$(scripts/ui js '!!document.querySelector("[data-chat-stop]")')" == true ]]
state_release reloaded-mid-turn

# Two prompts taken at one tool's end are two turns, as the file writes them: live, settled and after a reload.
sid="$(sid_of reply-settled)"
CS_NAME=taken-two _cs_open "$sid"
CS_NAME=taken-two CS_SID="$sid" _cs_send 'tool bash hold=settle,result'
hold wait settle --session "$sid" --timeout 30
CS_NAME=taken-two _cs_send_anyway 'tk one'
CS_NAME=taken-two _cs_send_anyway 'tk two'
scripts/ui until "$(_cs_rows_queued 2)" --timeout 10
hold release settle --session "$sid"
hold wait result --session "$sid" --timeout 30
bubbles='[...document.querySelectorAll("[data-seg-id$=\":user-text\"]")].map((e) => e.innerText).filter((t) => t.startsWith("tk ")).join("|")'
scripts/ui until "$bubbles === 'tk one|tk two'" --timeout 10
CS_NAME=taken-two CS_SID="$sid" _cs_reload
CS_NAME=taken-two _cs_open "$sid"
scripts/ui until "$bubbles === 'tk one|tk two'" --timeout 10
hold release result --session "$sid"
scripts/ui until "$idle && $(settled user-text 'tk two') && $bubbles === 'tk one|tk two'" --timeout 15
chat_check_reload "$sid"
