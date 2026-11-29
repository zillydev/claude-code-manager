#!/usr/bin/env bash
# Proof: each failure shows one notice in the app's words with the button that does what it says (Retry sends "continue" and keeps the draft, Edit puts the refused message back once, the sign-in notice has none and ⌘E, Enter reaches /login), a closed chat says nothing, nor does a failed turn once the prompt queued behind it has run, a killed host is a crash with no empty reply, a start that fails counts the prompts it gives back, the notice survives a reload but not an app restart, and a send to a folder that is gone names it.
# fixture: scripts/proofs/lib/states-fixture.sh
# config: {"sessions":{"chatPaneEnabled":true}}
set -euo pipefail
source scripts/chat-states.sh
source scripts/proofs/lib/chat-checks.sh
source scripts/proofs/lib/expect.sh

box='[data-chat-composer] textarea'
q() { scripts/ui js "$1"; }
focused() { scripts/ui until "!!document.activeElement?.matches($(_cs_js "$1"))" --timeout 10; }
xterm_focused() { focused '.xterm-helper-textarea'; }
notice_says() { scripts/ui until "$(_cs_failure "$1" "$2")" --timeout 10; }
notice_matches() { [[ "$(q 'document.querySelector("[data-chat-failure] > span").firstChild.textContent')" =~ $1 ]]; }
actions() { q '[...document.querySelectorAll("[data-chat-failure-action]")].map((b) => b.dataset.chatFailureAction + (b.className.includes("bg-[var(--color-accent-emphasis)]") ? "*" : "")).join(",")'; }
no_failure() { expect_exit 1 scripts/ui wait '[data-chat-failure]' --timeout "${1:-3}"; }
type_draft() { scripts/ui click "$box"; scripts/ui type "$1"; }
clear_box() { scripts/ui click "$box"; scripts/ui key cmd+a; scripts/ui key Backspace; }
covered_at_sizes() {
  local size
  for size in 1400x900 1000x520 700x600; do
    scripts/ui resize "${size%x*}" "${size#*x}"
    chat_expect "$1@$size" covered scripts/ui check covered
  done
  scripts/ui resize 1400 900
}

scripts/ui focus
scripts/ui resize 1400 900

# Each kind's sentence and buttons (primary marked *), in the app's words.
state_reach failed-server >/dev/null
notice_says server "Claude's servers had a problem, so this reply failed. Try again in a moment."
[[ "$(actions)" == 'retry*' ]]
covered_at_sizes failed-server
# The ⚠ row's time reads on one line beside Claude's long error text, at every size.
for size in 1400x900 1000x520 700x600; do
  scripts/ui resize "${size%x*}" "${size#*x}"
  [[ "$(q '(() => { const t = document.querySelector("[data-turn-api-error] > span"); return t.getBoundingClientRect().height < 1.5 * parseFloat(getComputedStyle(t).lineHeight); })()')" == true ]]
done
scripts/ui resize 1400 900
# From the box, Shift+Tab reaches Retry and Enter runs it: "continue" is sent, the draft stays.
type_draft 'my draft'
scripts/ui key shift+Tab
focused '[data-chat-failure-action="retry"]'
scripts/ui key Enter
scripts/ui until "$(_cs_settled 'Echo: continue')" --timeout 15
scripts/ui until "$(_cs_box_is 'my draft') && document.activeElement === document.querySelector($(_cs_js "$box"))" --timeout 5
no_failure
clear_box

state_reach failed-limit >/dev/null
notice_says limit "You've used your 5-hour limit."
notice_matches '^You.ve used your 5-hour limit\. It resets (at|tomorrow at|on) '
[[ "$(actions)" == retry ]]
covered_at_sizes failed-limit
# A reset on the next calendar day says tomorrow.
CS_SID="$(_cs_sid failed-limit)" CS_NAME=failed-limit _cs_send_anyway 'error limit-tomorrow'
notice_says limit "You've used your 5-hour limit. It resets tomorrow at 9:00 AM."

state_reach failed-limit-reset >/dev/null
notice_says limit 'Your 5-hour limit reset'
notice_matches '^Your 5-hour limit reset (at|on) '
[[ "$(actions)" == 'retry*' ]]
covered_at_sizes failed-limit-reset

state_reach failed-api-key >/dev/null
notice_says account "Claude can't use this account right now."
[[ "$(q 'document.querySelector("[data-chat-failure-detail]").innerText')" == 'Invalid API key · Fix external API key' ]]
[[ -z "$(actions)" ]]
covered_at_sizes failed-api-key

state_reach failed-too-long >/dev/null
notice_says too-long "This is more than the model can take at once, and compacting can't make it fit. Start a new session with + Claude, with less pasted or attached."
[[ -z "$(actions)" ]]
covered_at_sizes failed-too-long

state_reach failed-refusal >/dev/null
notice_says refusal "Claude's safeguards ended this reply. Edit your message and send it again."
[[ "$(actions)" == 'edit*' ]]
covered_at_sizes failed-refusal
scripts/ui click '[data-chat-failure-action="edit"]'
scripts/ui until "$(_cs_box_is 'error refusal')" --timeout 5
scripts/ui click '[data-chat-failure-action="edit"]'
[[ "$(q "$(_cs_box_is 'error refusal')")" == true ]]
clear_box

# The prompt queued behind a failed turn starts it over: once its reply settles there is no notice, nor after a reload.
state_reach failed-queued >/dev/null
no_failure
chat_check_reload "$(_cs_sid failed-queued)"
scripts/ui until "$(_cs_settled 'Echo: after the failure')" --timeout 15
no_failure

state_reach failed-turn >/dev/null
notice_says other 'This reply failed.'
[[ "$(q 'document.querySelector("[data-chat-failure-detail]").innerText')" == 'API Error: 529 Overloaded (fake-claude)' ]]
[[ "$(actions)" == 'retry*' ]]

# Not signed in: the instruction alone; ⌘E from the box, Enter on "Open here instead", and the TUI has the keys.
sid="$(state_reach failed-auth)"
notice_says auth "Claude wasn't signed in. To sign in, open this session in the Terminal tab (⌘E) and type /login there."
[[ -z "$(actions)" ]]
covered_at_sizes failed-auth
scripts/ui click "$box"
scripts/ui key cmd+e
focused '[data-terminal-take-over]'
scripts/ui key Enter
scripts/ui until "$(_cs_terminal_shows "fake-claude terminal: session $sid")" --timeout 15
xterm_focused
# The closed chat left no crash behind.
scripts/ui key cmd+e
scripts/ui click 'text=Chat here instead'
scripts/ui wait "$box" --timeout 10
no_failure
# Again, with the tab's terminal exited: Restart, then "Open here instead", each focused in turn.
CS_SID="$sid" CS_NAME=failed-auth _cs_send_anyway 'error auth'
notice_says auth "Claude wasn't signed in."
scripts/ui key cmd+e
focused '[data-terminal-restart]'
scripts/ui key Enter
focused '[data-terminal-take-over]'
scripts/ui key Enter
scripts/ui until "$(_cs_terminal_shows "fake-claude terminal: session $sid")" --timeout 15
xterm_focused
# The terminal exiting under the keys moves nothing: Enter there is not Restart.
scripts/ui key ctrl+d
scripts/ui wait '[data-terminal-restart]' --timeout 10
xterm_focused
scripts/ui key cmd+e

# A chat waiting on a question keeps Enter off the take-over.
state_reach question-one >/dev/null
scripts/ui key cmd+e
scripts/ui wait '[data-terminal-take-over]' --timeout 10
xterm_focused
expect_exit 1 scripts/ui until '!!document.activeElement?.matches("[data-terminal-take-over]")' --timeout 2
scripts/ui key cmd+e
scripts/ui wait '[data-chat-question]' --timeout 10
state_release question-one

# A session with no host, its Terminal tab never opened: ⌘E starts the TUI with the keys in it.
hist="$(_cs_sid history)"
CS_NAME=history _cs_open "$hist"
scripts/ui wait "$box" --timeout 10
scripts/ui key cmd+e
scripts/ui until "$(_cs_terminal_shows "fake-claude terminal: session $hist")" --timeout 15
xterm_focused
scripts/ui key cmd+e

# Killed from outside mid-reply: a crash with Retry, the streamed text gone, no empty reply under the prompt.
state_reach killed >/dev/null
notice_says crash 'Claude stopped unexpectedly. Your next message starts it again.'
[[ "$(actions)" == 'retry*' ]]
scripts/ui until "$(_cs_no_head_after 'error killed') && !$(_cs_live_block 'Half a sen')" --timeout 5
covered_at_sizes killed

# A crash and a failed turn come back after a reload, from the kept exit and the live host's snapshot.
state_reach crashed >/dev/null
notice_says crash 'crashed mid-turn'
chat_check_reload "$(_cs_sid crashed)"
notice_says crash 'Claude stopped unexpectedly. Your next message starts it again.'
notice_says crash 'fake-claude: crashed mid-turn on purpose'
[[ "$(actions)" == 'retry*' ]]
server="$(_cs_sid failed-server)"
CS_NAME=failed-server _cs_open "$server"
CS_SID="$server" CS_NAME=failed-server _cs_send_anyway 'error server'
notice_says server 'so this reply failed'
chat_check_reload "$server"
notice_says server 'so this reply failed'

# Claude couldn't start: the stand-in's line dim under the sentence.
state_reach failed-to-start >/dev/null
notice_says start "Claude couldn't start, so your message is back in the box."
[[ "$(q 'document.querySelector("[data-chat-failure-detail]").innerText')" == 'fake-claude: failed to start on purpose (scripts/hold set fail-start)' ]]
[[ -z "$(actions)" ]]
clear_box
# A start that fails with prompts queued behind it: the notice counts them, and all are back in the box.
starting="$(state_reach starting)"
type_draft 'queued one'; scripts/ui key Enter
type_draft 'queued two'; scripts/ui key Enter
scripts/ui until 'document.querySelectorAll("[data-chat-queued]").length === 2' --timeout 10
pkill -9 -f "$PWD/scripts/fake-claude .*--resume $starting"
notice_says start "Claude couldn't start, so your messages are back in the box."
scripts/ui until "$(_cs_box_is $'start me\n\nqueued one\n\nqueued two')" --timeout 5
clear_box

# A send to a session whose folder is gone names the folder, and the text goes back to the box.
gone="$PROOF_SANDBOX/work-folder-gone"
mv "$gone" "$gone.moved"
CS_NAME=folder-gone _cs_open "$(_cs_sid folder-gone)"
CS_SID="$(_cs_sid folder-gone)" CS_NAME=folder-gone _cs_send_anyway 'hello there'
scripts/ui until "(document.querySelector('[data-chat-error]')?.innerText ?? '').startsWith(\"Your message wasn't sent: this session's folder no longer exists (\")" --timeout 10
[[ "$(q 'document.querySelector("[data-chat-error]").innerText')" == *"work-folder-gone). It's back in the box." ]]
scripts/ui until "$(_cs_box_is 'hello there')" --timeout 5
mv "$gone.moved" "$gone"
clear_box

# After an app restart a failure is only its ⚠ row.
scripts/agent-app.sh restart --sandbox "$PROOF_SANDBOX" --agy-sandbox "$PROOF_AGY_SANDBOX" --agy-home "$PROOF_AGY_HOME" --config "$PROOF_CONFIG" >/dev/null
scripts/ui focus
CS_NAME=failed-server _cs_open "$server"
scripts/ui until "$(_cs_shows 'API Error: 500 Internal server error.')" --timeout 15
no_failure
