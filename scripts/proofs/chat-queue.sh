#!/usr/bin/env bash
# Proof: prompts sent while Claude works are rows in the dock, never the transcript; they open, come back with ↑ or Edit, withdraw to recall, are reached by Shift+Tab and their keys; Send now and ⌃Enter send them now; Esc stops only the turn on screen; a reload keeps them, and a closed window gives them back to the box.
# fixture: scripts/proofs/lib/states-fixture.sh
# A withdrawn text is placed by the wall clock it left the queue at, against the times Claude writes: one clock for both.
# clock: wall
# config: {"sessions":{"chatPaneEnabled":true}}
set -euo pipefail
source scripts/chat-states.sh
source scripts/proofs/lib/chat-checks.sh
source scripts/proofs/lib/expect.sh

sid_of() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("5c1a7e0d-2b4f-4c8e-9a3d-7e7e7e7e7e7e"), sys.argv[1]))' "$1"; }
js() { python3 -I -c 'import json, sys; print(json.dumps(sys.argv[1]))' "$1"; }
hold() { scripts/hold --sandbox "$PROOF_SANDBOX" "$@"; }
box='textarea[data-chat-input]'
q() { scripts/ui js "$1"; }
is() { [[ "$(q "$1")" == true ]]; }
rows() { q 'document.querySelectorAll("[data-chat-queued]").length'; }
row() { printf '[...document.querySelectorAll("[data-chat-queued]")].find((r) => r.innerText.includes(%s))' "$(js "$1")"; }
has_row() { is "!!$(row "$1")"; }
# Nothing behind is drawn as a prompt of the transcript.
no_prompt() { is "![...document.querySelectorAll('[data-chat-prompt]')].some((p) => p.innerText.includes($(js "$1")))"; }
box_is() { [[ "$(q "document.querySelector($(js "$box")).value")" == "$1" ]]; }
in_box() { is "document.activeElement === document.querySelector($(js "$box"))"; }
focused_row() { q '(document.activeElement?.closest("[data-chat-queued]")?.innerText ?? "").split("\n").pop()'; }
idle='!document.querySelector("[data-chat-stop]") && !document.querySelector("[data-chat-prompt][data-chat-live], [data-chat-block][data-chat-live]")'
settle() { scripts/ui until "$idle" --timeout 15; }
shown() { scripts/ui until "$(_cs_settled "$1")" --timeout 10; }
type_send() {
  scripts/ui click "$box"
  scripts/ui type "$1"
  scripts/ui key Enter
}
# A held reply in SESSION, then each of the rest queued behind it, each checked as a row from its Enter on.
behind() {
  CS_SID="$(sid_of "$1")"
  shift
  _cs_open
  scripts/ui wait "$box" --timeout 10
  type_send 'write hold=text'
  hold wait text --session "$CS_SID" --timeout 30
  local p
  for p in "$@"; do
    type_send "$p"
    has_row "$p"
    no_prompt "$p"
    scripts/ui until "!!$(row "$p") && !$(row "$p").hasAttribute('data-sending')" --timeout 10
  done
}
release_turn() {
  hold release all --session "$CS_SID"
  settle
}

scripts/ui focus

# A prompt sent while Claude is idle never shows a row, not even for a frame.
CS_SID="$(sid_of history)"
_cs_open
scripts/ui js --body 'window.__rowSeen = false; new MutationObserver(() => { if (document.querySelector("[data-chat-queued]")) window.__rowSeen = true; }).observe(document.body, { subtree: true, childList: true }); return true' >/dev/null
type_send 'sent while idle'
shown 'Echo: sent while idle'
is '!window.__rowSeen'

# Rows from Enter on, never a transcript prompt; nothing covered at three sizes; a click opens one.
state_reach queued-three >/dev/null
for p in 'queued prompt 1' 'queued prompt 2' 'queued prompt 3'; do no_prompt "$p"; done
for size in 1400x900 1000x520 700x600; do
  scripts/ui resize "${size%x*}" "${size#*x}"
  chat_expect "queued-three@$size" covered scripts/ui check covered
done
scripts/ui resize 1400 900
scripts/ui click "$(printf '[data-chat-queued="%s"] .text-sm' "$(q "$(row 'queued prompt 2').dataset.chatQueued")")"
is "$(row 'queued prompt 2').hasAttribute('data-open')"
state_release queued-three >/dev/null
shown 'queued prompt 3'

# ↑ in an empty box takes all of them back in order, and none of them runs after the turn.
state_reach queue-taken-back >/dev/null
[[ "$(rows)" == 0 ]]
box_is $'queued prompt 1\n\nqueued prompt 2'
hold release all --session "$(sid_of queue-taken-back)"
CS_SID="$(sid_of queue-taken-back)"
settle
expect_exit 1 scripts/ui until "$(_cs_settled 'Echo: queued prompt')" --timeout 1
box_is $'queued prompt 1\n\nqueued prompt 2'
_cs_clear_box

# Edit takes one back before the draft, the caret after it; Withdraw removes one, and ↑ recalls it after the turn.
behind question-several 'first queued' 'second queued' 'third queued'
scripts/ui click "$box"
scripts/ui type 'my draft'
scripts/ui click "[data-chat-queued=\"$(q "$(row 'second queued').dataset.chatQueued")\"] [data-chat-queue-edit]"
scripts/ui until "$(_cs_box_is $'second queued\n\nmy draft')" --timeout 10
is "document.activeElement.selectionStart === 'second queued'.length"
[[ "$(rows)" == 2 ]]
scripts/ui click "[data-chat-queued=\"$(q "$(row 'third queued').dataset.chatQueued")\"] [data-chat-queue-withdraw]"
scripts/ui until "$(_cs_rows_queued 1)" --timeout 10
_cs_clear_box
release_turn
shown 'Echo: first queued'
expect_exit 1 scripts/ui until "$(_cs_settled 'third queued')" --timeout 1
# In its place: before 'first queued', whose transcript line was written after it left the queue.
scripts/ui click "$box"
scripts/ui key ArrowUp
box_is 'first queued'
scripts/ui key ArrowUp
box_is 'third queued'
_cs_clear_box

# From the keyboard: Shift+Tab reaches the newest row, ↑ the one above, Backspace withdraws it, a letter goes to the box,
# and Enter on a row edits it.
behind question-parts 'key one' 'key two' 'key three'
scripts/ui click "$box"
scripts/ui key shift+Tab
[[ "$(focused_row)" == 'key three' ]]
scripts/ui key ArrowUp
[[ "$(focused_row)" == 'key two' ]]
scripts/ui key Backspace
scripts/ui until "$(_cs_rows_queued 2)" --timeout 10
[[ "$(focused_row)" == 'key three' ]]
scripts/ui key x
in_box
box_is x
_cs_clear_box
scripts/ui key shift+Tab
scripts/ui key ArrowUp
[[ "$(focused_row)" == 'key one' ]]
scripts/ui key Enter
scripts/ui until "$(_cs_box_is 'key one')" --timeout 10
in_box
[[ "$(rows)" == 1 ]]
_cs_clear_box
release_turn

# Send now stops the held reply and the queue runs, as one turn.
behind question-multi 'now one' 'now two'
scripts/ui click '[data-chat-queue-send-now]'
scripts/ui until "!!document.querySelector('[data-turn-interrupted]') && $(_cs_settled 'Echo: now one')" --timeout 15
[[ "$(rows)" == 0 ]]
settle

# ⌃Enter with an empty box sends the queue now.
behind question-long-700 'ctrl one'
scripts/ui click "$box"
scripts/ui key ctrl+Enter
shown 'Echo: ctrl one'
settle

# ⌃Enter with text sends it, then sends it now once Claude has queued it.
behind question-preview
scripts/ui click "$box"
scripts/ui type 'sent now with ctrl'
scripts/ui key ctrl+Enter
box_is ''
shown 'Echo: sent now with ctrl'
settle

# Esc with one queued keeps the cut reply and runs the queued prompt.
state_reach stopped-with-queued >/dev/null
is '!!document.querySelector("[data-turn-interrupted]")'
shown 'Echo: queued prompt 1'

# Esc after a turn's result and before the queued prompt's turn starts names the ended turn, so it is spared.
behind question-one 'spared one hold=queued'
hold release text --session "$CS_SID"
hold wait queued --session "$CS_SID" --timeout 15
scripts/ui click "$box"
scripts/ui key Escape
# Claude reads its stdin in order: once it has the prompt sent after the Esc, it has read the Esc.
type_send 'after the esc'
scripts/ui until "!$(row 'after the esc')?.hasAttribute('data-sending') && ($(row 'after the esc') || $(_cs_settled 'Echo: after the esc'))" --timeout 10
[[ "$(hold at --session "$CS_SID")" == queued ]] || { echo "the Esc stopped the queued turn: a Stop that crossed a turn's end was not spared" >&2; exit 1; }
hold release queued --session "$CS_SID"
shown 'Echo: spared one'
shown 'Echo: after the esc'
settle

# Waiting on a question: nothing covered, the keys line in the card, a row in view, ⌃Enter sends nothing, Shift+Tab to the card.
state_reach question-over-queue >/dev/null
for size in 1000x520 700x600; do
  scripts/ui resize "${size%x*}" "${size#*x}"
  chat_expect "question-over-queue@$size" covered scripts/ui check covered
  is '((c, k) => { const a = c.getBoundingClientRect(), b = k.getBoundingClientRect(); return b.top >= a.top && b.bottom <= a.bottom; })(document.querySelector("[data-chat-question]"), document.querySelector("[data-chat-request-keys]"))'
  is '((s, r) => { const a = s.getBoundingClientRect(), b = r.getBoundingClientRect(); return b.top >= a.top - 1 && b.bottom <= a.bottom + 1; })(document.querySelector("[data-chat-slot=queue]"), document.querySelector("[data-chat-queued]"))'
done
scripts/ui resize 1400 900
is '!document.querySelector("[data-chat-queue-send-now]")'
_cs_clear_box
scripts/ui key ctrl+Enter
is '!!document.querySelector("[data-chat-question]")'
[[ "$(rows)" == 3 ]]
scripts/ui key shift+Tab
is '!!document.activeElement?.closest("[data-chat-question]")'
state_release question-over-queue >/dev/null

# A follow-up Claude starts by itself has no prompt of its own: Esc stops it with a bare interrupt.
state_reach background-followup >/dev/null
scripts/ui click "$box"
scripts/ui key Escape
CS_SID="$(sid_of background-followup)"
settle
is '!!document.querySelector("[data-turn-interrupted]")'

# A reload keeps the rows, and Withdraw still works.
state_reach queued-reloaded >/dev/null
[[ "$(rows)" == 3 ]]
scripts/ui click "[data-chat-queued=\"$(q "$(row 'queued prompt 2').dataset.chatQueued")\"] [data-chat-queue-withdraw]"
scripts/ui until "$(_cs_rows_queued 2)" --timeout 10
state_release queued-reloaded >/dev/null
shown 'queued prompt 3'
expect_exit 1 scripts/ui until "$(_cs_settled 'queued prompt 2')" --timeout 1

# A reload while the queue starts shows no row of a prompt that started.
state_reach queued-reloaded-moving >/dev/null
[[ "$(rows)" == 0 ]]
state_release queued-reloaded-moving >/dev/null

# A window closed with prompts queued gives them to main's box when main shows the session: again after showing
# another, or already shown as the window closes.
CS_SID="$(sid_of question-then-permission)"
# close_queued away|here TEXT…: main shows another session, or this one, as the window closes.
close_queued() {
  local where="$1" p
  shift
  scripts/ui key cmd+n
  other="$(scripts/ui windows | python3 -I -c 'import json, sys; print([w["label"] for w in json.load(sys.stdin) if w["label"] != "main"][-1])')"
  scripts/ui -w "$other" wait 'text=Select a session to view' --timeout 15
  _cs_open "$CS_SID" "$other"
  _cs_box "$other"
  for p in 'write hold=text' "$@"; do
    scripts/ui -w "$other" click "$box"
    scripts/ui -w "$other" type "$p"
    scripts/ui -w "$other" key Enter
    if [[ "$p" == write* ]]; then hold wait text --session "$CS_SID" --timeout 30; fi
  done
  scripts/ui -w "$other" until "document.querySelectorAll('[data-chat-queued]:not([data-sending])').length === $#" --timeout 10
  scripts/ui until "$(_cs_shows 'This session is open in another window.')" --timeout 10
  if [[ "$where" == away ]]; then _cs_open "$(sid_of history)"; fi
  scripts/ui -w "$other" key cmd+w
  scripts/ui -w "$other" wait 'text=Close anyway' --timeout 10
  scripts/ui -w "$other" click 'text=Close anyway'
  scripts/ui until "!$(_cs_shows 'This session is open in another window.')" --timeout 15
  [[ "$(scripts/ui windows)" != *"\"$other\""* ]]
}
_cs_open
close_queued away 'kept A' 'kept B'
_cs_open
scripts/ui until "$(_cs_box_is $'kept A\n\nkept B')" --timeout 10
_cs_clear_box
close_queued here 'kept C'
scripts/ui until "$(_cs_box_is 'kept C')" --timeout 10
_cs_clear_box
