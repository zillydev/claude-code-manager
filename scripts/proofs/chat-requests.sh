#!/usr/bin/env bash
# Proof: Claude's questions and permissions are answered from the box: arrows and Enter, or words; a number in the box is always text and never moves the highlight, and ⌥ and a number picks nothing there; a bare number on the card focused by Shift+Tab picks; a draft is kept; Enter in a card's first half second, twice or by ⌃Enter does nothing; a guarded call starts on Allow, a marked one on Deny, kept in view as the window shrinks; Esc stops; a reload keeps the card where it was.
# fixture: scripts/proofs/lib/states-fixture.sh
# config: {"sessions":{"chatPaneEnabled":true}}
set -euo pipefail
source scripts/chat-states.sh
source scripts/proofs/lib/expect.sh

sid_of() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("5c1a7e0d-2b4f-4c8e-9a3d-7e7e7e7e7e7e"), sys.argv[1]))' "$1"; }
js() { python3 -I -c 'import json, sys; print(json.dumps(sys.argv[1]))' "$1"; }
hold() { scripts/hold --sandbox "$PROOF_SANDBOX" "$@"; }
# The history session holds a Bash call's card, which the transcript-control step focuses.
sid="$(sid_of history)"
CS_SID="$sid"
box='textarea[data-chat-input]'
card='[data-chat-question], [data-chat-permission]'
idle='!document.querySelector("[data-chat-stop]") && !document.querySelector("[data-chat-prompt][data-chat-live], [data-chat-block][data-chat-live]")'
q() { scripts/ui js "$1"; }
is() { [[ "$(q "$1")" == true ]]; }
# Sends PROMPT held before its first line, so focus can be placed before its card arrives.
send_held() {
  scripts/ui click "$box"
  if [[ "$1" == *hold=* ]]; then scripts/ui type "$1"; else scripts/ui type "$1 hold=@1"; fi
  scripts/ui key Enter
  hold wait @1 --session "$sid" --timeout 30
}
arrive() {
  hold release @1 --session "$sid"
  scripts/ui wait "$card" --timeout 10
}
# The reply to the newest prompt says TEXT; unsaid: it does not, within a second.
said_js() {
  printf '%s' "((p) => !!p && [...document.querySelectorAll('.chat-scroller [data-seg-id], .chat-scroller [data-chat-block]')].some((e) => (p.compareDocumentPosition(e) & Node.DOCUMENT_POSITION_FOLLOWING) && e.innerText.includes($(js "$1"))))([...document.querySelectorAll('.chat-scroller [data-seg-id\$=\":user-text\"], .chat-scroller [data-chat-prompt]')].pop())"
}
said() { scripts/ui until "$(said_js "$1")" --timeout 10; }
unsaid() { expect_exit 1 scripts/ui until "$(said_js "$1")" --timeout 1; }
settle() { scripts/ui until "$idle" --timeout 15; }
box_is() { [[ "$(q "document.querySelector($(js "$box")).value")" == "$1" ]]; }
in_box() { is "document.activeElement === document.querySelector($(js "$box"))"; }
active() { q '((a) => a?.closest("[data-chat-permission]") ? a.dataset.chatOption : a?.innerText ?? "")(document.querySelector("[data-chat-question] [data-active], [data-chat-permission] [data-active]"))'; }
role() { q 'document.querySelector("[data-chat-role]").dataset.chatRole'; }
refusal() { q 'document.querySelector("[data-chat-refusal]")?.innerText ?? ""'; }
blur() { scripts/ui js --body 'document.activeElement?.blur(); return true' >/dev/null; }
clear() { _cs_clear_box; }

scripts/ui focus
scripts/ui resize 1400 900
_cs_open
_cs_box

# A question: the keyboard goes to the box; ↓ and Enter choose the second option. ⌥2 in the box picks nothing: the box
# types its symbol (the driver sends ⌥2's ™ as the keyboard does) and the highlight stays. On the card focused by
# Shift+Tab a number picks, and 3, naming no option, does nothing.
scripts/ui js --body 'window.__lastAlt = null; window.addEventListener("keydown", (e) => { if (e.altKey) window.__lastAlt = { key: e.key, code: e.code }; }, true); return true' >/dev/null
send_held 'ask me'
blur
arrive
in_box
[[ "$(role)" == stop ]]
[[ "$(q "document.querySelector($(js "$box")).placeholder")" == 'Type your own answer…' ]]
_cs_card_ready
scripts/ui key ArrowDown
scripts/ui key Enter
said 'You picked Second option.'
settle
send_held 'ask me'
blur
arrive
_cs_card_ready
scripts/ui key alt+2
is 'window.__lastAlt?.code === "Digit2" && !/[0-9]/.test(window.__lastAlt.key)'
box_is '™'
[[ "$(active)" == *'First option'* ]]
unsaid 'You picked'
is '!!document.querySelector("[data-chat-question]")'
clear
scripts/ui key shift+Tab
is 'document.activeElement === document.querySelector("[data-chat-question]")'
scripts/ui key 3
[[ "$(active)" == *'First option'* ]]
unsaid 'You picked'
is '!!document.querySelector("[data-chat-question]")'
scripts/ui key 2
said 'You picked Second option.'
settle
in_box
box_is ''

# A number in the box is text: alone it neither picks nor moves the highlight, and Enter answers with it; so do "3 kiwis",
# "2 cups" on the own-answer row and "take 2". Nothing is queued.
send_held 'ask me'
arrive
_cs_card_ready
scripts/ui key 2
box_is 2
[[ "$(active)" == *'First option'* ]]
[[ "$(role)" == answer ]]
[[ "$(q 'document.querySelector("[data-chat-role]").innerText')" == *Answer* ]]
[[ "$(q 'document.querySelector("[data-chat-request-keys]").innerText')" == 'Enter answers with your text' ]]
unsaid 'You picked'
is '!!document.querySelector("[data-chat-question]")'
scripts/ui key Enter
said 'You picked 2.'
settle
box_is ''
send_held 'ask multi'
arrive
_cs_card_ready
scripts/ui key 3
box_is 3
[[ "$(active)" == *Apple* ]]
[[ "$(q 'document.querySelectorAll("[data-chat-question] [data-picked]").length')" == 0 ]]
scripts/ui type ' kiwis'
scripts/ui key Enter
said 'You picked 3 kiwis.'
settle
box_is ''
send_held 'ask me'
arrive
_cs_card_ready
scripts/ui key ArrowDown
scripts/ui key ArrowDown
is 'document.querySelector("[data-chat-question] [data-chat-own-answer]")?.hasAttribute("data-active")'
scripts/ui type '2 cups'
box_is '2 cups'
is '!!document.querySelector("[data-chat-question]")'
scripts/ui key Enter
said 'You picked 2 cups.'
settle
is "!document.querySelector('[data-chat-queued]') && ![...document.querySelectorAll('[data-chat-prompt][data-chat-live]')].some((p) => p.innerText.includes('2 cups'))"
box_is ''
send_held 'ask me'
arrive
_cs_card_ready
scripts/ui type 'take 2'
box_is 'take 2'
is '!!document.querySelector("[data-chat-question]")'
scripts/ui key Enter
said 'You picked take 2.'
settle
box_is ''

# From the transcript Enter only focuses the box, and a digit lands in the box as text; Enter answers with it.
scroller() { scripts/ui js --body 'document.querySelector(".chat-scroller").focus(); return true' >/dev/null; }
send_held 'ask me'
scroller
arrive
in_box
_cs_card_ready
scroller
scripts/ui key Enter
in_box
box_is ''
is '!!document.querySelector("[data-chat-question]")'
scroller
scripts/ui key 2
box_is 2
[[ "$(active)" == *'First option'* ]]
is '!!document.querySelector("[data-chat-question]")'
scripts/ui key Enter
said 'You picked 2.'
settle

# On a control in the transcript focus stays: Enter is the control's, and a letter still lands in the box.
header='[...document.querySelectorAll(".chat-scroller button")].find((b) => b.innerText.includes("Bash"))'
send_held 'ask me'
scripts/ui js --body "$header.focus(); return true" >/dev/null
arrive
is "document.activeElement === $header"
opened="$(q "$header.innerText.trim()[0]")"
scripts/ui key Enter
[[ "$(q "$header.innerText.trim()[0]")" != "$opened" ]]
is '!!document.querySelector("[data-chat-question]")'
box_is ''
scripts/ui key x
in_box
box_is x
clear
_cs_card_ready
scripts/ui key Enter
said 'You picked First option.'
settle

# In a text field outside the pane focus stays, and the field keeps what is typed.
filter='input[placeholder^="Filter"]'
send_held 'ask me'
scripts/ui click "$filter"
arrive
is "document.activeElement === document.querySelector($(js "$filter"))"
scripts/ui type zz
[[ "$(q "document.querySelector($(js "$filter")).value")" == zz ]]
box_is ''
scripts/ui key cmd+a
scripts/ui key Backspace
scripts/ui click "$box"
_cs_card_ready
scripts/ui key Enter
said 'You picked First option.'
settle

# Under an overlay focus stays where it was: the keys list open over the pane keeps the box from taking it.
send_held 'ask me'
blur
scripts/ui key cmd+/
scripts/ui wait '[data-keys-list]' --timeout 5
arrive
expect_exit 1 in_box
is '!!document.querySelector("[data-keys-list]")'
scripts/ui key Escape
scripts/ui wait '[data-keys-list]' --gone --timeout 5
is '!!document.querySelector("[data-chat-question]")'
scripts/ui click "$box"
_cs_card_ready
scripts/ui key Enter
said 'You picked First option.'
settle

# Tab from the transcript never lands on a part's chevron, and a chevron focused keeps its own Enter: it steps the parts
# and never answers, even on the last part.
part_is() { is "document.querySelector('[data-chat-question]')?.dataset.chatPart === '$1'"; }
chevron() { scripts/ui js --body "document.querySelector('[data-chat-question] button[title^=\"$1\"]').focus(); return true" >/dev/null; }
send_held 'ask parts'
arrive
_cs_card_ready
scroller
for _ in $(seq 40); do
  scripts/ui key Tab
  is '!document.activeElement?.closest("[data-chat-question]")'
  if in_box; then break; fi
done
in_box
chevron Next
scripts/ui key Enter
part_is 1
chevron Previous
scripts/ui key Enter
part_is 0
unsaid 'You picked'
scripts/ui click "$box"
scripts/ui key Escape
scripts/ui wait '[data-chat-question]' --gone --timeout 10
settle
clear

# Several parts: → and ← keep a choice; a part answered in words shows it and puts it back in an empty box; a reload on
# part 2 comes back there with part 1 kept; the last part sends both.
send_held 'ask parts'
arrive
_cs_card_ready
scripts/ui key ArrowRight
is 'document.querySelector("[data-chat-question]").dataset.chatPart === "1"'
scripts/ui key ArrowLeft
scripts/ui type 'green tea'
scripts/ui key Enter
is 'document.querySelector("[data-chat-question]").dataset.chatPart === "1"'
box_is ''
scripts/ui key ArrowLeft
is 'document.querySelector("[data-chat-question] [data-chat-own-answer]").innerText.includes("Your answer: green tea")'
box_is 'green tea'
scripts/ui key Enter
is 'document.querySelector("[data-chat-question]").dataset.chatPart === "1"'
box_is ''
scripts/ui key ArrowDown
_cs_reload
_cs_open
scripts/ui wait '[data-chat-question]' --timeout 10
is 'document.querySelector("[data-chat-question]").dataset.chatPart === "1"'
[[ "$(active)" == *Evening* ]]
_cs_card_ready
scripts/ui click "$box"
scripts/ui key Enter
said 'You picked green tea and Evening.'
settle
box_is ''

# Several parts by number on the focused card: a part's number chooses it and moves on, the last part's sends both.
send_held 'ask parts'
arrive
_cs_card_ready
scripts/ui key shift+Tab
scripts/ui key 2
part_is 1
box_is ''
scripts/ui key 1
said 'You picked Coffee and Morning.'
settle
box_is ''

# Multi-select: Space ticks, a number on the focused card ticks or unticks at once, Enter sends the ticks.
send_held 'ask multi'
arrive
_cs_card_ready
scripts/ui key ' '
scripts/ui key ArrowDown
scripts/ui key ArrowDown
scripts/ui key ' '
[[ "$(q 'document.querySelectorAll("[data-chat-question] [data-picked]").length')" == 2 ]]
scripts/ui key shift+Tab
scripts/ui key 1
box_is ''
[[ "$(q 'document.querySelectorAll("[data-chat-question] [data-picked]").length')" == 1 ]]
scripts/ui key Tab
in_box
scripts/ui key Enter
said 'You picked Cherry.'
settle

# The highlighted option's preview shows under the options and follows the highlight.
preview='document.querySelector("[data-chat-question] [data-chat-preview]")?.innerText ?? ""'
send_held 'ask preview'
arrive
_cs_card_ready
[[ "$(q "$preview")" == *'return a + b'* ]]
scripts/ui key ArrowDown
[[ "$(q "$preview")" == *'Return the sum of a and b.'* ]]
scripts/ui key Enter
scripts/ui wait '[data-chat-question]' --gone --timeout 10
settle

# A draft typed before the card came stays; its first Enter asks, the second answers with it. Shift+Tab and a bare number
# choose on the card and keep it.
send_held 'ask me'
scripts/ui type 'my own words'
arrive
box_is 'my own words'
_cs_card_ready
scripts/ui key Enter
[[ "$(refusal)" == "Claude asked while you were typing. Enter again answers with your text, or Shift+Tab to choose on the card and keep it." ]]
is '!!document.querySelector("[data-chat-question]")'
# ⌥T's notice takes the line's place; the next Enter shows the early-draft line again and answers nothing.
scripts/ui key alt+t
[[ "$(refusal)" == "These models always think: lower the effort instead (⌥P)." ]]
box_is 'my own words'
scripts/ui key Enter
[[ "$(refusal)" == "Claude asked while you were typing. Enter again answers with your text, or Shift+Tab to choose on the card and keep it." ]]
is '!!document.querySelector("[data-chat-question]")'
scripts/ui key shift+Tab
is 'document.activeElement === document.querySelector("[data-chat-question]")'
is 'document.querySelector("[data-chat-request-keys]").innerText.includes("Tab to go back to the box")'
scripts/ui key 2
said 'You picked Second option.'
in_box
box_is 'my own words'
scripts/ui wait '[data-chat-refusal]' --gone --timeout 5
settle
clear
send_held 'guard'
scripts/ui type 'my own words'
arrive
_cs_card_ready
scripts/ui key Enter
[[ "$(refusal)" == *"Enter again denies the call with your text"* ]]
scripts/ui key Enter
said 'You declined the Bash call: The user doesn'"'"'t want to proceed with this tool use.'
said 'the user said:'
said 'my own words'
settle
clear

# Arrival: an Enter or a number on its way as the card is drawn neither allows the call nor answers the question.
scripts/ui js --body 'window.__lastEnter = window.__lastDigit = null; window.addEventListener("keydown", (e) => { if (e.key === "Enter") window.__lastEnter = e.timeStamp; if (e.code === "Digit1") window.__lastDigit = e.timeStamp; }, true); return true' >/dev/null
send_held 'guard'
hold release @1 --session "$sid"
scripts/ui wait '[data-chat-permission]' --timeout 10
scripts/ui key Enter
ready="$(q 'document.querySelector("[data-chat-permission]")?.dataset.readyAt ?? "gone"')"
[[ "$ready" != gone ]] || { echo "the Enter pressed as the card was drawn took it" >&2; exit 1; }
early="$(q "window.__lastEnter < $ready")"
[[ "$early" == true ]] || { echo "the driver pressed Enter after the card's first half second: this step tests nothing" >&2; exit 1; }
is '!!document.querySelector("[data-chat-permission]")'
[[ "$(active)" == allow ]]
expect_exit 1 scripts/ui until "document.querySelector('.chat-scroller').innerText.includes('Done: the Bash call ran.')" --timeout 1
_cs_card_ready
scripts/ui key Enter
said 'Done: the Bash call ran.'
settle
send_held 'guard'
hold release @1 --session "$sid"
scripts/ui wait '[data-chat-permission]' --timeout 10
scripts/ui key 1
ready="$(q 'document.querySelector("[data-chat-permission]")?.dataset.readyAt ?? "gone"')"
[[ "$ready" != gone ]] || { echo "the 1 typed as the card was drawn took it" >&2; exit 1; }
early="$(q "window.__lastDigit < $ready")"
[[ "$early" == true ]] || { echo "the driver typed 1 after the card's first half second: this step tests nothing" >&2; exit 1; }
is '!!document.querySelector("[data-chat-permission]")'
[[ "$(active)" == allow ]]
box_is 1
unsaid 'Done: the Bash call ran.'
_cs_card_ready
clear
scripts/ui key Enter
said 'Done: the Bash call ran.'
settle
send_held 'ask me'
scripts/ui type 'queued behind'
scripts/ui key Enter
hold release @1 --session "$sid"
scripts/ui wait '[data-chat-question]' --timeout 10
scripts/ui key Enter
ready="$(q 'document.querySelector("[data-chat-question]")?.dataset.readyAt ?? "gone"')"
[[ "$ready" != gone ]] || { echo "the Enter pressed as the card was drawn took it" >&2; exit 1; }
early="$(q "window.__lastEnter < $ready")"
[[ "$early" == true ]] || { echo "the driver pressed Enter after the card's first half second: this step tests nothing" >&2; exit 1; }
is '!!document.querySelector("[data-chat-question]")'
is "[...document.querySelectorAll('[data-chat-queued]')].some((p) => p.innerText.includes('queued behind'))"
_cs_card_ready
scripts/ui key Enter
scripts/ui wait '[data-chat-question]' --gone --timeout 10
said 'You picked First option.'
settle

# Twice: a number then two Enters in one burst of native keys answer once with it, and neither Enter sends anything as a
# prompt.
picked='(document.querySelector(".chat-scroller").innerText.match(/You picked 2\./g) ?? []).length'
before="$(q "$picked")"
send_held 'ask me'
arrive
_cs_card_ready
scripts/ui type $'2\n\n'
said 'You picked 2.'
settle
[[ "$(q "$picked")" == $((before + 1)) ]]
is "![...document.querySelectorAll('.chat-scroller [data-seg-id\$=\":user-text\"]')].some((e) => e.innerText.trim() === '2')"
box_is ''
[[ "$(refusal)" != *"wasn't sent"* ]]

# ⌃Enter while Claude waits: with text, a line and nothing sent; with an empty box, nothing.
send_held 'ask me'
arrive
_cs_card_ready
scripts/ui type 'later'
scripts/ui key ctrl+Enter
[[ "$(refusal)" == 'Claude is waiting for your answer: Enter answers with your text, Esc stops the reply.' ]]
box_is later
is '!!document.querySelector("[data-chat-question]")'
clear
scripts/ui key ctrl+Enter
is '!!document.querySelector("[data-chat-question]") && !!document.querySelector("[data-chat-stop]")'
scripts/ui key Enter
said 'You picked First option.'
settle
send_held 'guard'
arrive
_cs_card_ready
scripts/ui type 'later'
scripts/ui key ctrl+Enter
[[ "$(refusal)" == 'Claude is waiting for your answer: Enter denies the call with your text, Esc stops the reply.' ]]
is '!!document.querySelector("[data-chat-permission]")'
unsaid 'You declined'
clear
scripts/ui key Enter
said 'Done: the Bash call ran.'
settle

# A guarded call: its header, focused before the request, goes with it and the box takes the keyboard; Allow first; the
# command drawn once, as the transcript draws it; ↓ then Enter denies and nothing runs.
send_held 'guard hold=@1,settle'
hold release @1 --session "$sid"
hold wait settle --session "$sid" --timeout 30
scripts/ui js --body "[...document.querySelectorAll('.chat-scroller button')].filter((b) => b.innerText.includes('rm -rf')).pop().focus(); return true" >/dev/null
hold release settle --session "$sid"
scripts/ui wait '[data-chat-permission]' --timeout 10
in_box
[[ "$(active)" == allow ]]
is "!/[{]\\s*\"command\"/.test(document.querySelector('[data-chat-permission]').innerText) && document.querySelector('[data-chat-permission]').innerText.includes('rm -rf /Volumes/ccm-probe-missing')"
waiting_calls="$(q "document.querySelector('.chat-scroller').innerText.split('rm -rf /Volumes/ccm-probe-missing').length")"
_cs_card_ready
scripts/ui key ArrowDown
[[ "$(active)" == deny ]]
scripts/ui key Enter
said 'You declined the Bash call: The user denied this.'
settle
[[ "$(q "document.querySelector('.chat-scroller').innerText.split('rm -rf /Volumes/ccm-probe-missing').length")" -gt "$waiting_calls" ]]
send_held 'guard'
arrive
_cs_card_ready
scripts/ui key shift+Tab
scripts/ui key 2
said 'You declined the Bash call: The user denied this.'
settle
in_box
box_is ''
send_held 'guard'
arrive
_cs_card_ready
scripts/ui key 2
box_is 2
[[ "$(active)" == allow ]]
is 'document.querySelector("[data-chat-role]").innerText.includes("Deny")'
unsaid 'You declined'
scripts/ui key Enter
said 'the user said:'
scripts/ui until '/the user said:\s*2(?![0-9])/.test(document.querySelector(".chat-scroller").innerText)' --timeout 10
settle
box_is ''
send_held 'guard'
arrive
_cs_card_ready
scripts/ui type 'use a temp dir, 1 of them'
box_is 'use a temp dir, 1 of them'
is 'document.querySelector("[data-chat-role]").innerText.includes("Deny")'
scripts/ui key Enter
said 'the user said:'
said 'use a temp dir, 1 of them'
settle
box_is ''
send_held 'guard'
arrive
_cs_card_ready
scripts/ui key Enter
said 'Done: the Bash call ran.'
settle

# A call a subagent asks for says so.
send_held 'guard agent'
arrive
is 'document.querySelector("[data-chat-permission]").innerText.includes("Asked by a subagent")'
_cs_card_ready
scripts/ui key Enter
said 'Done: the Bash call ran.'
settle

# A call Claude marks: Deny first; 1 typed in the box is text, and 1 on the focused card is refused; Enter denies; ↑
# Enter allows.
send_held 'guard strict'
arrive
is '!!document.querySelector("[data-chat-permission][data-default-to-no]")'
[[ "$(active)" == deny ]]
_cs_card_ready
scripts/ui key 1
box_is 1
[[ "$(active)" == deny ]]
[[ "$(refusal)" == '' ]]
clear
scripts/ui key shift+Tab
scripts/ui key 1
[[ "$(active)" == deny ]]
[[ "$(refusal)" == 'Choose Allow with ↑ and Enter' ]]
is '!!document.querySelector("[data-chat-permission]")'
unsaid 'Done: the Bash call ran.'
scripts/ui key Tab
in_box
box_is ''
scripts/ui key Enter
said 'You declined the Bash call: The user denied this.'
settle
send_held 'guard strict'
arrive
_cs_card_ready
scripts/ui key ArrowUp
scripts/ui key Enter
said 'Done: the Bash call ran.'
settle
# Under a dock made taller by a queue, the highlighted Deny stays in its scroller's view as the window shrinks.
send_held 'guard strict'
for i in 1 2 3; do scripts/ui type "queued $i"; scripts/ui key Enter; done
arrive
[[ "$(active)" == deny ]]
deny_shows='((m, a) => { const r = m.getBoundingClientRect(), b = a.getBoundingClientRect(); return b.top >= r.top - 1 && b.bottom <= r.bottom + 1; })(document.querySelector("[data-chat-permission]").children[1], document.querySelector("[data-chat-permission] [data-active]"))'
for size in 1000x520 700x600; do
  scripts/ui resize "${size%x*}" "${size#*x}"
  scripts/ui until "$deny_shows" --timeout 5
done
scripts/ui resize 1400 900
_cs_card_ready
scripts/ui key Enter
scripts/ui wait '[data-chat-permission]' --gone --timeout 10
settle

# Esc with a card up stops the reply; the box keeps its draft and part 1's own answer. ⌃C on a focused card does too.
send_held 'ask parts'
arrive
_cs_card_ready
scripts/ui type 'oolong'
scripts/ui key Enter
is 'document.querySelector("[data-chat-question]").dataset.chatPart === "1"'
scripts/ui type 'a draft'
scripts/ui key Escape
scripts/ui wait '[data-chat-question]' --gone --timeout 10
settle
scripts/ui wait '[data-turn-interrupted]' --timeout 10
[[ "$(q "document.querySelector($(js "$box")).value")" == *oolong* && "$(q "document.querySelector($(js "$box")).value")" == *'a draft'* ]]
clear
interrupted="$(q 'document.querySelectorAll("[data-turn-interrupted]").length')"
send_held 'ask me'
arrive
scripts/ui key shift+Tab
is 'document.activeElement === document.querySelector("[data-chat-question]")'
scripts/ui key ctrl+c
scripts/ui wait '[data-chat-question]' --gone --timeout 10
settle
scripts/ui until "document.querySelectorAll('[data-turn-interrupted]').length > $interrupted" --timeout 10

# A host gone while a card is up: the card goes, the text stays in the box, and so does an earlier part's own answer,
# also when the host died while the page was reloading.
send_held 'ask me'
arrive
scripts/ui type 'keep me'
pkill -f "fake-claude.*$sid"
scripts/ui wait '[data-chat-question]' --gone --timeout 10
box_is 'keep me'
clear
send_held 'ask parts'
arrive
_cs_card_ready
scripts/ui type 'green tea'
scripts/ui key Enter
part_is 1
pkill -f "fake-claude.*$sid"
scripts/ui wait '[data-chat-question]' --gone --timeout 10
box_is 'green tea'
clear
send_held 'ask parts'
arrive
_cs_card_ready
scripts/ui type 'oolong'
scripts/ui key Enter
part_is 1
# The reloaded page opens no session, so nothing in it hears the host go.
_cs_reload
pkill -f "fake-claude.*$sid"
_cs_open
_cs_box
scripts/ui until "document.querySelector($(js "$box")).value === 'oolong'" --timeout 10
is '!document.querySelector("[data-chat-question]")'
clear

# A window closed with a card up takes its host and the card with it: an earlier part's own answer comes back in the box
# of the window showing the session.
scripts/ui key cmd+n
other="$(scripts/ui windows | python3 -I -c 'import json, sys; print([w["label"] for w in json.load(sys.stdin) if w["label"] != "main"][-1])')"
scripts/ui -w "$other" wait 'text=Select a session to view' --timeout 15
_cs_open "$sid" "$other"
_cs_box "$other"
scripts/ui -w "$other" click "$box"
scripts/ui -w "$other" type 'ask parts hold=@1'
scripts/ui -w "$other" key Enter
hold wait @1 --session "$sid" --timeout 30
hold release @1 --session "$sid"
scripts/ui -w "$other" until '(() => { const c = document.querySelector("[data-chat-question]"); return !!c && performance.now() >= Number(c.dataset.readyAt); })()' --timeout 10
scripts/ui -w "$other" type 'darjeeling'
scripts/ui -w "$other" key Enter
scripts/ui -w "$other" until 'document.querySelector("[data-chat-question]")?.dataset.chatPart === "1"' --timeout 10
scripts/ui until "$(_cs_shows 'This session is open in another window.')" --timeout 10
scripts/ui -w "$other" key cmd+w
# A session waiting on the user is not mid-turn, so the close asks only when the fixture's activity says otherwise.
if scripts/ui -w "$other" wait 'text=Close anyway' --timeout 2 >/dev/null 2>&1; then scripts/ui -w "$other" click 'text=Close anyway'; fi
scripts/ui until "document.querySelector($(js "$box"))?.value === 'darjeeling'" --timeout 10
[[ "$(scripts/ui windows)" != *"\"$other\""* ]]
is '!document.querySelector("[data-chat-question]")'
clear

# A card in a session left for another is there on coming back, where it was, with the box focused.
send_held 'ask me'
arrive
_cs_card_ready
scripts/ui key ArrowDown
_cs_open "$(sid_of reply-settled)"
scripts/ui wait '[data-chat-question]' --gone --timeout 10
_cs_open
scripts/ui wait '[data-chat-question]' --timeout 10
[[ "$(active)" == *'Second option'* ]]
in_box
_cs_card_ready
scripts/ui key Enter
said 'You picked Second option.'
settle

# A reload with a card up brings it back, and its keys work.
send_held 'ask me'
arrive
_cs_card_ready
scripts/ui key ArrowDown
_cs_reload
_cs_open
scripts/ui wait '[data-chat-question]' --timeout 10
[[ "$(active)" == *'Second option'* ]]
scripts/ui click "$box"
_cs_card_ready
scripts/ui key Enter
said 'You picked Second option.'
settle

# Nothing covers the question or its keys at any size, and at 700×600 the keys line stays in the card's box.
for s in question-long-700 permission-edit permission-guarded; do
  state_reach "$s" >/dev/null
  for size in 1400x900 1000x520 700x600; do
    scripts/ui resize "${size%x*}" "${size#*x}"
    scripts/ui check covered
  done
  is '((c, k) => { const a = c.getBoundingClientRect(), b = k.getBoundingClientRect(); return b.top >= a.top && b.bottom <= a.bottom; })(document.querySelector("[data-chat-question], [data-chat-permission]"), document.querySelector("[data-chat-request-keys]"))'
  scripts/ui resize 1400 900
  state_release "$s"
done
