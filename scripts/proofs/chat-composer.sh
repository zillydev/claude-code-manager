#!/usr/bin/env bash
# Proof: the composer card keeps a draft and its caret at its end across a switch and a reload, makes new lines with ⌃J, ⌥Enter and \ Enter, keeps quotes and dashes as typed, recalls prompts and commands with ↑/↓, takes a printable key from the transcript, gives its button the right role, stops on Esc without touching the box behind an overlay's Esc, keeps every key from the dock behind the keys list, closes the list when a shortcut moves the keyboard, scrolls it in a short window, leaves the + Claude popover its own keys, keeps the keyboard in the box over a sidebar ⌘-click and gives the pick its Esc, returns a crash's queued prompt, carries a start-screen draft to a recent session, opens Details as a popover, follows the reading column, measures the box again when its width or the font size changes, and keeps the caret's line in view when a card squeezes the box.
# fixture: scripts/proofs/lib/states-fixture.sh
# config: {"sessions":{"chatPaneEnabled":true}}
set -euo pipefail
source scripts/chat-states.sh
source scripts/proofs/lib/expect.sh

box='textarea[data-chat-input]'
q() { python3 -I -c 'import json, sys; print(json.dumps(sys.argv[1]))' "$1"; }
value_is() { scripts/ui until "document.querySelector('$box')?.value === $(q "$1")" --timeout 5; }
role_is() { scripts/ui until "document.querySelector('[data-chat-role]')?.dataset.chatRole === '$1'" --timeout 10; }
row() { printf '[data-session-id="%s"]' "$1"; }
open() {
  scripts/ui js "document.querySelector($(q "$(row "$1")")).scrollIntoView({block: 'center'})" >/dev/null
  scripts/ui click "$(row "$1")" >/dev/null
  scripts/ui wait "$box" --timeout 10 >/dev/null
}
clear_box() { scripts/ui click "$box" >/dev/null; scripts/ui key cmd+a >/dev/null; scripts/ui key Backspace >/dev/null; value_is ""; }

scripts/ui focus
scripts/ui resize 1400 900 >/dev/null

# New lines, and a draft that outlives a session switch and a reload.
history="$(state_reach history)"
scripts/ui click "$box" >/dev/null
scripts/ui type 'one\' >/dev/null; scripts/ui key Enter >/dev/null
scripts/ui type 'two' >/dev/null; scripts/ui key ctrl+j >/dev/null
scripts/ui type 'three' >/dev/null; scripts/ui key alt+Enter >/dev/null
scripts/ui type 'four' >/dev/null
value_is $'one\ntwo\nthree\nfour'
role_is send
# The box draws its own caret, centred on the letters and 1.2 ems tall: WebKit's spans the line box, mostly above them.
caret='document.querySelector("[data-chat-caret]")'
[[ "$(scripts/ui js "getComputedStyle(document.querySelector('$box')).caretColor")" == "rgba(0, 0, 0, 0)" ]]
[[ "$(scripts/ui js "Math.abs($caret.getBoundingClientRect().height - 1.2 * parseFloat(getComputedStyle(document.querySelector('$box')).fontSize)) < 0.5")" == true ]]
at="$(scripts/ui js "Math.round($caret.getBoundingClientRect().left)")"
scripts/ui key ArrowLeft >/dev/null
scripts/ui until "Math.round($caret?.getBoundingClientRect().left) < $at" --timeout 2
scripts/ui key shift+ArrowLeft >/dev/null
scripts/ui until "!$caret" --timeout 2
scripts/ui key cmd+ArrowDown >/dev/null
scripts/ui until "!!$caret" --timeout 2
# The selection is drawn too: one band per line, as wide as its text, never to the box's right edge.
scripts/ui key cmd+a >/dev/null
scripts/ui until 'document.querySelectorAll("[data-chat-selection]").length === 4' --timeout 2
[[ "$(scripts/ui js "[...document.querySelectorAll('[data-chat-selection]')].every((b) => b.getBoundingClientRect().width < document.querySelector('$box').clientWidth / 4)")" == true ]]
scripts/ui key ArrowRight >/dev/null
scripts/ui until '!document.querySelector("[data-chat-selection]") && !!document.querySelector("[data-chat-caret]")' --timeout 2
open "$(_cs_sid markdown)"
expect_exit 1 value_is $'one\ntwo\nthree\nfour'
open "$history"
value_is $'one\ntwo\nthree\nfour'
# The kept draft's caret is at its end: a key typed in the transcript adds to it.
scripts/ui click '.chat-scroller' >/dev/null
scripts/ui key 5 >/dev/null
value_is $'one\ntwo\nthree\nfour5'
scripts/ui key Backspace >/dev/null
value_is $'one\ntwo\nthree\nfour'
_cs_reload
open "$history"
value_is $'one\ntwo\nthree\nfour'
clear_box

# Quotes and dashes reach the box as typed: macOS's smart substitution is off in the app.
scripts/ui click "$box" >/dev/null
scripts/ui type "git push --force 'origin' \"main\"" >/dev/null
value_is "git push --force 'origin' \"main\""
clear_box

# Nothing floats over the newest line for a reader at the bottom.
[[ "$(scripts/ui js 'document.querySelectorAll("button[title=\"Scroll to top\"], button[title=\"Scroll to latest\"]").length')" == 0 ]]

# Recall: ↑ from an empty box brings back the previous prompt, ↓ past the newest empties it.
scripts/ui click "$box" >/dev/null
scripts/ui key ArrowUp >/dev/null
value_is "which scripts drive the app?"
scripts/ui key ArrowDown >/dev/null
value_is ""
# A slash command is recalled like a prompt: /context is local-command's newest.
state_reach local-command >/dev/null
scripts/ui click "$box" >/dev/null
scripts/ui key ArrowUp >/dev/null
value_is "/context"
clear_box

# A running turn: Stop, a key typed in the transcript lands in the box and makes the button Queue; Esc closes the keys
# list alone, then stops the turn without clearing the box.
state_reach tool-running >/dev/null
role_is stop
scripts/ui until 'document.querySelector("[data-chat-slot=activity]").innerText.includes("Running Bash")' --timeout 5
scripts/ui click '.chat-scroller' >/dev/null
scripts/ui key q >/dev/null
value_is "q"
role_is queue
scripts/ui key cmd+/ >/dev/null
scripts/ui wait '[data-keys-list]' --timeout 5 >/dev/null
scripts/ui key Escape >/dev/null
scripts/ui wait '[data-keys-list]' --gone --timeout 5 >/dev/null
role_is queue
scripts/ui key Escape >/dev/null
role_is send
value_is "q"
clear_box

# The keys list holds the keyboard, a click on its title too: over a question card, ⌥P, ↓ and Enter, a letter and a number
# reach neither the model menu, the card nor the box; Esc closes the list alone and gives the box its focus back.
state_reach question-several >/dev/null
chip="$(scripts/ui js 'document.querySelector("[data-chat-model]").innerText')"
scripts/ui click "$box" >/dev/null
scripts/ui key cmd+/ >/dev/null
scripts/ui wait '[data-keys-list]' --timeout 5 >/dev/null
scripts/ui click 'text=Keys in a chat session' >/dev/null
scripts/ui key alt+p >/dev/null
expect_exit 1 scripts/ui until '!!document.querySelector("[data-chat-menu=model]")' --timeout 3
scripts/ui key ArrowDown >/dev/null
expect_exit 1 scripts/ui until '[...document.querySelectorAll("[data-chat-option]")].findIndex((b) => b.hasAttribute("data-active")) !== 0' --timeout 3
scripts/ui key Enter >/dev/null
expect_exit 1 scripts/ui until 'document.querySelector("[data-chat-question]")?.dataset.chatPart !== "0"' --timeout 3
for k in a 4; do scripts/ui key "$k" >/dev/null; done
value_is ""
[[ "$(scripts/ui js 'document.querySelector("[data-chat-model]").innerText')" == "$chip" ]]
scripts/ui key Escape >/dev/null
scripts/ui wait '[data-keys-list]' --gone --timeout 5 >/dev/null
scripts/ui until "document.activeElement === document.querySelector('$box') && !!document.querySelector('[data-chat-question]')" --timeout 5

# A shortcut of the app's that moves the keyboard closes the list: ⌘⇧F to find here, ⌘E to the Terminal tab below.
scripts/ui key cmd+/ >/dev/null
scripts/ui wait '[data-keys-list]' --timeout 5 >/dev/null
scripts/ui key cmd+shift+f >/dev/null
scripts/ui wait '[data-keys-list]' --gone --timeout 5 >/dev/null
scripts/ui until 'document.activeElement?.placeholder === "Search all sessions…"' --timeout 5
scripts/ui key cmd+1 >/dev/null
state_release question-several >/dev/null

# In a window too short for it, the keys list stays inside the window and scrolls its rows: its title and, after End,
# its last row (⌘/) are both in view.
shown='(el, box) => { const b = el.getBoundingClientRect(), c = box.getBoundingClientRect(); return b.top >= Math.max(0, c.top) - 0.5 && b.bottom <= Math.min(innerHeight, c.bottom) + 0.5; }'
for size in "1000 520" "700 600"; do
  scripts/ui resize $size >/dev/null
  scripts/ui click "$box" >/dev/null
  scripts/ui key cmd+/ >/dev/null
  scripts/ui wait '[data-keys-list]' --timeout 5 >/dev/null
  scripts/ui until "($shown)(document.querySelector('[data-keys-list]'), document.documentElement)" --timeout 5
  scripts/ui key End >/dev/null
  scripts/ui until "($shown)([...document.querySelectorAll('[data-keys-list] tr')].at(-1), document.querySelector('[data-keys-rows]'))" --timeout 5
  scripts/ui key Escape >/dev/null
  scripts/ui wait '[data-keys-list]' --gone --timeout 5 >/dev/null
done
scripts/ui resize 1400 900 >/dev/null

# ⌘E takes the list away with the pane, so the terminal's first Esc is its own.
open "$history"
scripts/ui click "$box" >/dev/null
scripts/ui key cmd+/ >/dev/null
scripts/ui wait '[data-keys-list]' --timeout 5 >/dev/null
scripts/ui key cmd+e >/dev/null
# A list hidden with the pane counts as gone to `wait --gone`, so ask the DOM.
scripts/ui until 'document.activeElement?.classList.contains("xterm-helper-textarea") && !document.querySelector("[data-keys-list]")' --timeout 10
scripts/ui key cmd+e >/dev/null
scripts/ui wait 'text=This session is running in the Terminal tab.' --timeout 5 >/dev/null
# Chat takes the session back, so the steps after this one find its box.
scripts/ui click 'text=Chat here instead' >/dev/null
scripts/ui wait "$box" --timeout 10 >/dev/null

# ⌃C from the transcript and ⌘. from anywhere stop a turn too.
state_reach thinking >/dev/null
role_is stop
scripts/ui click '.chat-scroller' >/dev/null
scripts/ui key ctrl+c >/dev/null
role_is send
state_reach text-mid-sentence >/dev/null
role_is stop
scripts/ui key cmd+. >/dev/null
role_is send

# The + Claude popover keeps its keys during a turn: typing fills its path field, not the box; Esc closes it alone.
path='input[placeholder^="paste a directory"]'
running="$(state_reach tool-running)"
role_is stop
scripts/ui click 'text=+ Claude' >/dev/null
scripts/ui wait "$path" --timeout 5 >/dev/null
scripts/ui type '/tmp' >/dev/null
scripts/ui until "document.querySelector('$path')?.value === '/tmp'" --timeout 5
value_is ""
scripts/ui key cmd+a >/dev/null; scripts/ui key Backspace >/dev/null
scripts/ui key Escape >/dev/null
scripts/ui wait "$path" --gone --timeout 5 >/dev/null
role_is stop
# A ⌘-click in the sidebar leaves the keyboard in the box: Enter neither opens the row nor drops the pick, and a letter
# is typed. The pick is the innermost thing: the first Esc clears it and Claude keeps working, the next stops it.
other="$(scripts/ui js "[...document.querySelectorAll('[data-session-id]')].map((e) => e.dataset.sessionId).find((id) => id !== '$running')")"
scripts/ui click "$box" >/dev/null
scripts/ui click --mods cmd "$(row "$other") button" >/dev/null
scripts/ui wait 'text=2 selected' --timeout 5 >/dev/null
scripts/ui key Enter >/dev/null
scripts/ui type z >/dev/null
value_is "z"
scripts/ui until "document.activeElement === document.querySelector('$box') && document.body.innerText.includes('2 selected') && document.querySelector('[aria-current=true][data-session-id]')?.dataset.sessionId === '$running'" --timeout 5
scripts/ui key Escape >/dev/null
scripts/ui wait 'text=2 selected' --gone --timeout 5 >/dev/null
expect_exit 1 scripts/ui until "document.querySelector('[data-chat-role]')?.dataset.chatRole === 'send'" --timeout 3
value_is "z"
scripts/ui key Escape >/dev/null
role_is send
clear_box

# A crash gives back the prompt Claude had queued and not started.
state_reach crashed-queued >/dev/null
value_is "queued before the crash"
clear_box

# Details is a popover under the header, closed on Esc.
state_reach details-open >/dev/null
scripts/ui wait '[data-details-popover]' --timeout 5 >/dev/null
scripts/ui key Escape >/dev/null
scripts/ui wait '[data-details-popover]' --gone --timeout 5 >/dev/null

# The reading column: the dock is 56 rem (plus its padding) wide when Centred, the pane's width when Wide.
dock_w() { scripts/ui js 'Math.round(document.querySelector("[data-chat-dock]").getBoundingClientRect().width / parseFloat(getComputedStyle(document.documentElement).fontSize))'; }
[[ "$(scripts/ui js 'document.documentElement.dataset.readingColumn')" == centred ]]
[[ "$(dock_w)" == 58 ]]
scripts/ui key cmd+, >/dev/null
scripts/ui click 'text=Wide' >/dev/null
scripts/ui until 'document.documentElement.dataset.readingColumn === "wide"' --timeout 5
scripts/ui key Escape >/dev/null
(( $(dock_w) > 58 ))
scripts/ui key cmd+, >/dev/null
scripts/ui click 'text=Centred' >/dev/null
scripts/ui until 'document.documentElement.dataset.readingColumn === "centred"' --timeout 5
scripts/ui key Escape >/dev/null

# A font size change measures the empty box again: its height is the new line's, with nothing to scroll.
fits="(t => t.offsetHeight === t.scrollHeight && t.offsetHeight === Math.round(parseFloat(getComputedStyle(t).lineHeight)))(document.querySelector('$box'))"
scripts/ui until "$fits" --timeout 5
font_step() {
  scripts/ui key cmd+, >/dev/null
  scripts/ui click "text=$1" >/dev/null; scripts/ui click "text=$1" >/dev/null
  scripts/ui wait "text=$2" --timeout 5 >/dev/null
  scripts/ui key Escape >/dev/null
  scripts/ui until "$fits" --timeout 5
}
font_step + 16px
font_step − 14px

# A width change measures a wrapped draft again: taller in a narrow window, back to its old height in a wide one.
height='document.querySelector("textarea[data-chat-input]").offsetHeight'
scripts/ui click "$box" >/dev/null
scripts/ui type "$(printf 'word %.0s' {1..40})" >/dev/null
scripts/ui until "$height === document.querySelector('$box').scrollHeight" --timeout 5
wide="$(scripts/ui js "$height")"
scripts/ui resize 700 600 >/dev/null
scripts/ui until "$height === document.querySelector('$box').scrollHeight && $height > $wide" --timeout 5
scripts/ui resize 1400 900 >/dev/null
scripts/ui until "$height === $wide" --timeout 5
clear_box

# A draft on a new session's start screen goes with the user to a recent session whose box is empty.
state_reach new-session-draft >/dev/null
# No reply's usage is known on a start screen: the dock shows no context count, not 0.
[[ "$(scripts/ui js "!!document.querySelector('[data-chat-context]')")" == false ]]
draft="$(scripts/ui js "document.querySelector('$box').value")"
[[ -n "$draft" ]]
scripts/ui click '[data-recent-session]' >/dev/null
scripts/ui until "!document.querySelector('[data-new-session]') && document.querySelector('$box')?.value === $(q "$draft")" --timeout 10
clear_box

# A card arriving over a long draft squeezes the box, which keeps the caret's line in view.
scripts/ui resize 1000 520 >/dev/null
turn="$(state_reach turn-done)"
scripts/ui click "$box" >/dev/null
scripts/ui type 'ask me hold=@1' >/dev/null; scripts/ui key Enter >/dev/null
scripts/hold --sandbox "$PROOF_SANDBOX" wait @1 --session "$turn" --timeout 30 >/dev/null
for i in 1 2 3 4 5 6 7; do scripts/ui type "line $i" >/dev/null; scripts/ui key shift+Enter >/dev/null; done
scripts/ui type 'line 8' >/dev/null
scripts/hold --sandbox "$PROOF_SANDBOX" release @1 --session "$turn" >/dev/null
scripts/ui wait '[data-chat-slot="request"] [tabindex]' --timeout 10 >/dev/null
squeezed="(t => t.clientHeight < t.scrollHeight)(document.querySelector('$box'))"
scripts/ui until "$squeezed" --timeout 5
scripts/ui until "(t => document.activeElement === t && t.scrollTop + t.clientHeight >= t.scrollHeight - 1)(document.querySelector('$box'))" --timeout 5
_cs_card_ready
scripts/ui key Enter >/dev/null
scripts/ui wait 'text=Enter again answers with your text' --timeout 5 >/dev/null
scripts/ui key Enter >/dev/null
role_is send
scripts/ui resize 1400 900 >/dev/null
