#!/usr/bin/env bash
# Proof: / opens a menu of Claude's commands here (project and claude.ai tagged, refused and internal names left out); only a prefix match is highlighted, so a TUI name typed whole is refused, not swapped for a lookalike; Enter runs the highlighted row keeping the rest of the text, a click runs one with the box still focused, Tab completes with the hint as ghost text, Esc closes it without stopping Claude and ⌃Enter runs the row now; a command's output sits under it after a reload, /compact's is not drawn, and a TUI command reads the same; Go to Terminal and Send anyway do what they say; ↑ recall, a session switch and a waiting question open nothing; a synced skill reads as a command; another folder's list refuses nothing.
# fixture: scripts/proofs/lib/states-fixture.sh
# config: {"sessions":{"chatPaneEnabled":true}}
set -euo pipefail
source scripts/chat-states.sh
source scripts/proofs/lib/chat-checks.sh
source scripts/proofs/lib/expect.sh

box='[data-chat-composer] textarea'
menu='[data-chat-menu="slash"]'
q() { scripts/ui js "$1"; }
rows() { q "[...document.querySelectorAll('$menu [data-chat-command]')].map((r) => r.dataset.chatCommand).join(',')"; }
active() { q "document.querySelector('$menu [data-chat-command][data-active]')?.dataset.chatCommand ?? ''"; }
row_text() { q "document.querySelector('[data-chat-command=\"$1\"]').innerText"; }
type_box() { scripts/ui click "$box"; scripts/ui type "$1"; }
clear_box() { scripts/ui click "$box"; scripts/ui key cmd+a; scripts/ui key Backspace; scripts/ui wait "$menu" --gone --timeout 5; }
refusal_says() { scripts/ui until "$(_cs_refusal "$1")" --timeout 5; }
refusal_actions() { q '[...document.querySelectorAll("[data-chat-refusal-action]")].map((b) => b.innerText).join(",")'; }
# The outputs drawn under a command turn naming `$1`, and a mark that there are more than `$2` of them.
outputs_js() { printf "[...document.querySelectorAll('[data-chat-output]')].filter((o) => o.closest('[data-msg-uuids]')?.innerText.includes(%s)).length" "$(_cs_js "$1")"; }
outputs_under() { q "$(outputs_js "$1")"; }
more_outputs() { printf '%s > %s' "$(outputs_js "$1")" "$2"; }
box_focused() { scripts/ui until "document.activeElement === document.querySelector($(_cs_js "$box"))" --timeout 5; }

scripts/ui focus
scripts/ui resize 1400 900

# 1. / opens the menu: Claude's commands alphabetically, tagged by source, without what is refused or internal.
sid="$(state_reach slash-menu)"
[[ "$(rows)" == "chrome-browser,compact,config,context,doctor,effort,model,slash-cmd,slash-skill,usage" ]]
[[ "$(row_text slash-cmd)" == *project ]]
[[ "$(row_text chrome-browser)" == *claude.ai ]]
# 12. Over the transcript at each size, it covers no control's text.
for size in 1400x900 1000x520 700x600; do
  scripts/ui resize "${size%x*}" "${size#*x}"
  chat_expect "slash-menu@$size" covered scripts/ui check covered
done
scripts/ui resize 1400 900
clear_box

# 2. /co highlights /compact; ↓ ↓ moves to /context; Enter runs it and its output sits under it, after a reload too.
before="$(outputs_under /context)"
type_box '/co'
scripts/ui until "document.querySelector('$menu [data-active]')?.dataset.chatCommand === 'compact'" --timeout 5
scripts/ui key ArrowDown
scripts/ui key ArrowDown
[[ "$(active)" == context ]]
scripts/ui key Enter
scripts/ui wait "$menu" --gone --timeout 5
scripts/ui until "$_cs_idle_mark && $(more_outputs /context "$before")" --timeout 15
chat_expect slash-menu chat_check_reload chat_check_reload "$sid"

# 3. A TUI name typed whole is refused, never run as the row that only resembles it.
turns="$(_cs_rows)"
type_box '/plan'
[[ "$(rows)" == usage && -z "$(active)" ]]
scripts/ui key Enter
refusal_says '/plan works only in the Terminal tab.'
[[ "$(refusal_actions)" == "Go to Terminal" ]]
clear_box
type_box '/chrome'
[[ "$(rows)" == chrome-browser && -z "$(active)" ]]
scripts/ui key Enter
refusal_says '/chrome works only in the Terminal tab.'
[[ "$(_cs_rows)" == "$turns" ]]
clear_box

# 4. Correcting the first word of a longer text reopens the menu; its pick replaces only that word.
type_box '/slash-cdm hello'
expect_exit 1 scripts/ui wait "$menu" --timeout 1
q "document.querySelector($(_cs_js "$box")).setSelectionRange(8, 10)"
scripts/ui type 'md'
scripts/ui until "document.querySelector('$menu [data-active]')?.dataset.chatCommand === 'slash-cmd'" --timeout 5
scripts/ui key Enter
scripts/ui until "$_cs_idle_mark && $(_cs_settled 'commanded hello')" --timeout 15

# 5. A click on a row runs it, and the box keeps focus.
before="$(outputs_under /context)"
type_box '/con'
scripts/ui click '[data-chat-command="context"]'
box_focused
scripts/ui until "$(more_outputs /context "$before")" --timeout 15

# 6. Tab completes and leaves the argument hint as ghost text until something is typed.
type_box '/slash-cmd'
scripts/ui key Tab
scripts/ui until "$(_cs_box_is '/slash-cmd ') && document.querySelector('[data-chat-ghost]')?.innerText === '<word>'" --timeout 5
expect_exit 1 scripts/ui wait "$menu" --timeout 1
scripts/ui type 'x'
scripts/ui wait '[data-chat-ghost]' --gone --timeout 5
scripts/ui key Enter
scripts/ui until "$_cs_idle_mark && $(_cs_settled 'commanded x')" --timeout 15

# 7. While a turn runs, Esc closes the menu and Claude goes on; ⌃Enter on /conte stops the reply and runs /context.
CS_SID="$sid" CS_NAME=slash-menu _cs_send 'write hold=text'
_cs_hold wait text --session "$sid" --timeout 30
type_box '/'
scripts/ui wait "$menu" --timeout 5
scripts/ui key Escape
scripts/ui wait "$menu" --gone --timeout 5
[[ "$(_cs_hold at --session "$sid")" == text* ]]
scripts/ui until "$(_cs_live_block 'Echo: w')" --timeout 5
scripts/ui type 'conte'
scripts/ui wait "$menu" --timeout 5
before="$(outputs_under /context)"
scripts/ui key ctrl+Enter
scripts/ui until "$_cs_idle_mark && $(more_outputs /context "$before")" --timeout 15
expect_exit 1 scripts/ui until "[...document.querySelectorAll('[data-seg-id]')].some((e) => e.innerText.trim() === '/conte')" --timeout 2

# 8. After a failed turn, /help is refused under its failure notice; Go to Terminal shows the tab, focused on taking the session over.
CS_SID="$sid" CS_NAME=slash-menu _cs_send 'fail please'
scripts/ui until "$_cs_idle_mark && $(_cs_failure other 'This reply failed.')" --timeout 15
type_box '/help'
scripts/ui key Enter
refusal_says '/help works only in the Terminal tab.'
[[ "$(q '(() => { const s = [...document.querySelector("[data-chat-slot=notice]").children]; const f = s.findIndex((e) => e.matches("[data-chat-failure]")); return f >= 0 && f < s.findIndex((e) => e.matches("[data-chat-refusal]")); })()')" == true ]]
scripts/ui click '[data-chat-refusal-action="terminal"]'
scripts/ui until "document.body.innerText.includes('This session is live in chat in this window.')" --timeout 10
scripts/ui until '!!document.activeElement?.matches("[data-terminal-take-over]")' --timeout 10
scripts/ui key cmd+e
scripts/ui wait "$box" --timeout 10
scripts/ui until "$(_cs_box_is '/help')" --timeout 5
clear_box

# 9. A name Claude doesn't list is refused with both ways on; Send anyway sends it.
type_box '/nope'
scripts/ui key Enter
refusal_says "Claude doesn't list /nope here. It may work in the Terminal tab."
[[ "$(refusal_actions)" == "Send anyway,Go to Terminal" ]]
scripts/ui click '[data-chat-refusal-action="send-anyway"]'
scripts/ui until "$_cs_idle_mark && $(_cs_settled 'Echo: /nope')" --timeout 15

# 10. /config runs as Claude's; ↑ recalls into a closed menu and steps on.
type_box '/config'
scripts/ui key Enter
scripts/ui until "$_cs_idle_mark && $(_cs_settled 'Usage: /config key=value')" --timeout 15
scripts/ui click "$box"
scripts/ui key ArrowUp
scripts/ui until "$(_cs_box_is '/config')" --timeout 5
expect_exit 1 scripts/ui wait "$menu" --timeout 1
scripts/ui key ArrowUp
scripts/ui until "$(_cs_box_is '/nope')" --timeout 5
expect_exit 1 scripts/ui wait "$menu" --timeout 1
clear_box

# 16. A synced skill sent reads as a command turn, never a user bubble, once its reply has settled.
type_box '/chrome-browser tabs'
scripts/ui key Enter
scripts/ui until "$_cs_idle_mark && $(_cs_settled 'skilled tabs')" --timeout 15
[[ "$(q "[...document.querySelectorAll('[data-seg-id\$=\":command\"]')].some((e) => e.innerText.includes('/chrome-browser'))")" == true ]]
[[ "$(q "[...document.querySelectorAll('[data-seg-id\$=\":user-text\"]')].some((e) => e.innerText.includes('/chrome-browser'))")" == false ]]

# 13. Another session selected closes the menu; back, the restored / opens nothing.
type_box '/'
scripts/ui wait "$menu" --timeout 5
CS_NAME=slash-menu _cs_open "$(_cs_sid history)"
scripts/ui wait "$menu" --gone --timeout 5
CS_NAME=slash-menu _cs_open "$sid"
scripts/ui until "$(_cs_box_is '/')" --timeout 10
expect_exit 1 scripts/ui wait "$menu" --timeout 1
clear_box

# 14. A question's arrival closes the menu, and / typed while it waits opens nothing.
CS_SID="$sid" CS_NAME=slash-menu _cs_send 'ask me hold=@1,ask'
_cs_hold wait @1 --session "$sid" --timeout 30
type_box '/'
scripts/ui wait "$menu" --timeout 5
_cs_hold release @1 --session "$sid"
scripts/ui wait '[data-chat-question]' --timeout 15
scripts/ui wait "$menu" --gone --timeout 5
clear_box
type_box '/'
expect_exit 1 scripts/ui wait "$menu" --timeout 1
clear_box
CS_SID="$sid" _cs_answer

# 15. /compact: its command turn and the divider say it; its "Compacted" is not drawn.
type_box '/compact'
scripts/ui key Enter
scripts/ui until "$_cs_idle_mark && $(_cs_shows 'Conversation compacted')" --timeout 15
[[ "$(q "[...document.querySelectorAll('[data-seg-id\$=\":command\"]')].some((e) => e.innerText.trim() === '/compact')")" == true ]]
[[ "$(outputs_under /compact)" == 0 ]]

# 17. A command run in the TUI reads in the Manager view as a command turn with its output, never as markup.
state_reach slash-tui >/dev/null
[[ "$(q "[...document.querySelectorAll('[data-chat-output]')].filter((o) => o.closest('[data-msg-uuids]')?.innerText.includes('/context') && o.innerText.includes('Context usage')).length")" == 2 ]]
[[ "$(q "document.body.innerText.includes('<command-name>') || document.body.innerText.includes('<local-command-stdout>')")" == false ]]

# 11. A new session in a folder no host has run in: another folder's list, its project commands left out, refusing nothing.
mkdir -p "$PROOF_SANDBOX/work-elsewhere"
scripts/ui click 'text=+ Claude'
scripts/ui click 'input[placeholder^="paste a directory"]'
scripts/ui type "$PROOF_SANDBOX/work-elsewhere"
scripts/ui click 'text=Create'
scripts/ui wait '[data-new-session]' --timeout 10
type_box '/'
scripts/ui until "!!document.querySelector('$menu [data-chat-command=\"context\"]')" --timeout 5
[[ ",$(rows)," == *,context,* && ",$(rows)," == *,chrome-browser,* && ",$(rows)," != *,slash-cmd,* ]]
[[ "$(q "document.querySelector('$menu').innerText")" == *"This folder's own commands show once Claude has started here."* ]]
scripts/ui type 'nope'
scripts/ui key Enter
scripts/ui until "$(_cs_settled 'Echo: /nope')" --timeout 15
expect_exit 1 scripts/ui wait '[data-chat-refusal]' --timeout 1
