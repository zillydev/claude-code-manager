#!/usr/bin/env bash
# Proof: the activity row names each step of a turn with its time and the turn's, a still dot while Claude waits, a retry counting down with its cause, compaction, and how the last turn ended with the tasks left running; a reload keeps the step and both clocks; the row never moves or covers anything.
# fixture: scripts/proofs/lib/states-fixture.sh
# config: {"sessions":{"chatPaneEnabled":true}}
set -euo pipefail
source scripts/chat-states.sh
source scripts/proofs/lib/chat-checks.sh

hold() { scripts/hold --sandbox "$PROOF_SANDBOX" "$@"; }
q() { scripts/ui js "$1"; }
is() { [[ "$(q "$1")" == true ]]; }
row='document.querySelector("[data-activity]")'
step() { q "$row?.dataset.activityStep ?? \"\""; }
says() { scripts/ui until "($row?.innerText ?? '').includes($(_cs_js "$1"))" --timeout "${2:-10}"; }
at_step() { scripts/ui until "$row?.dataset.activityStep === $(_cs_js "$1")" --timeout 10; }
icon_is() { [[ "$(q "$row?.dataset.activityIcon")" == "$1" ]]; }
no_spinner() { is "!document.querySelector('[data-chat-slot=\"activity\"] [role=\"status\"]')"; }
shown() { is "!!document.querySelector($(_cs_js "$1"))?.checkVisibility()"; }
# The turn's time in seconds, as the row reads it.
secs='(() => { const t = document.querySelector("[data-activity-turn-time]")?.innerText ?? ""; const m = /^(?:(\d+)m )?(\d+)s$/.exec(t); return m ? Number(m[1] ?? 0) * 60 + Number(m[2]) : -1; })()'
seconds() { q "$secs"; }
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

state_reach starting >/dev/null
at_step starting
says 'Starting Claude…'
# A reload while Claude starts keeps the step, Stop and the prompt in the transcript: the host holds it, so no row.
sid="$(_cs_sid starting)"
CS_NAME=starting CS_SID="$sid" _cs_reload
CS_NAME=starting _cs_open "$sid"
at_step starting
is "!!document.querySelector('[data-chat-stop]') && $(_cs_live_prompt 'start me') && $(_cs_rows_queued 0)"
state_release starting

# A session hosted in the Terminal tab or live in another window draws no row above the notice.
state_reach hosted-terminal >/dev/null
is "!$row"
state_release hosted-terminal
state_reach hosted-other-window >/dev/null
is "!$row"
state_release hosted-other-window

# Each step's words, its time beside them, the turn's time at the right edge.
state_reach thinking >/dev/null
at_step thinking
[[ "$(q 'document.querySelector("[data-activity-tokens]")?.innerText ?? ""')" =~ ^\ ·\ [0-9,]+\ tokens$ ]]
[[ "$(q "$row.innerText")" == Thinking* ]]
shown '[data-activity-tokens]'
scripts/ui resize 700 600
is '!document.querySelector("[data-activity-tokens]").checkVisibility()'
scripts/ui resize 1400 900
state_release thinking

state_reach input-bash >/dev/null
at_step preparing
says 'Writing Bash'
state_release input-bash

state_reach tool-running >/dev/null
at_step running
says 'Running Bash'
is '!!document.querySelector("[data-activity-step-time][data-clock]") && !!document.querySelector("[data-activity-turn-time][data-clock]")'
icon_is spinner
covered_at_sizes tool-running

# Held there: a reload gives back the same step and the same clocks, counting on.
scripts/ui until "$secs >= 3" --timeout 10
before_turn="$(q "$row.dataset.activityTurnSince")"
before_step="$(q "$row.dataset.activityStepSince")"
before_secs="$(seconds)"
CS_NAME=tool-running CS_SID="$(_cs_sid tool-running)" _cs_reload
CS_NAME=tool-running _cs_open "$(_cs_sid tool-running)"
scripts/ui wait '[data-activity]' --timeout 10
[[ "$(step)" == running ]]
[[ "$(q "$row.dataset.activityTurnSince")" == "$before_turn" && "$(q "$row.dataset.activityStepSince")" == "$before_step" ]]
(( $(seconds) >= before_secs ))

# The row's box through the rest of the turn: Running, Working, Writing, Done, at one height and one y.
q '(() => { const s = document.querySelector("[data-chat-slot=\"activity\"]"); window.__rowBoxes = []; window.__rowSteps = []; const note = () => { const r = s.getBoundingClientRect(); window.__rowBoxes.push(`${r.y}/${r.height}`); window.__rowSteps.push(s.querySelector("[data-activity]")?.dataset.activityStep ?? ""); }; note(); new MutationObserver(note).observe(s, { subtree: true, childList: true, characterData: true, attributes: true }); return true; })()' >/dev/null
state_release tool-running
says 'Done in'
[[ "$(q 'new Set(window.__rowBoxes).size')" == 1 ]]
[[ "$(q 'window.__rowSteps.filter((s, i, a) => s && s !== a[i - 1]).join(",")')" == running,*done ]]
is 'window.__rowSteps.includes("working") || window.__rowSteps.includes("writing")'

state_reach after-result >/dev/null
at_step working
says 'Working'
state_release after-result
state_reach tools-three >/dev/null
at_step working
state_release tools-three

# Waiting on a card: the still dot in the spinner's place, the turn's time on; allowed, the call runs, never Waiting again.
state_reach question-one >/dev/null
at_step waiting
says 'Waiting for your answer'
icon_is still
no_spinner
is '!document.querySelector("[data-activity-step-time]") && !!document.querySelector("[data-activity-turn-time]")'
state_release question-one

state_reach permission-bash >/dev/null
at_step waiting
icon_is still
no_spinner
q '(() => { const s = document.querySelector("[data-chat-slot=\"activity\"]"); window.__afterAllow = []; new MutationObserver(() => window.__afterAllow.push(s.querySelector("[data-activity]")?.dataset.activityStep ?? "")).observe(s, { subtree: true, childList: true, attributes: true }); return true; })()' >/dev/null
state_release permission-bash
q 'window.__afterAllow.join(",")' | grep -q .
is '(() => { const a = window.__afterAllow.filter(Boolean); const left = a.findIndex((s) => s !== "waiting"); return left >= 0 && !a.slice(left).includes("waiting") && a.slice(left).some((s) => ["running", "working", "writing", "done"].includes(s)); })()'

# A retry counts its delay down with its cause, then says it is out until the reply starts.
state_reach retrying-countdown >/dev/null
at_step retrying
says 'Retrying in'
is '!!document.querySelector("[data-activity-countdown][data-clock]")'
says "Claude's servers had a problem"
scripts/ui resize 700 600
is '!document.querySelector("[data-activity-cause]").checkVisibility()'
scripts/ui resize 1400 900
says 'Retrying (attempt 1 of 10)' 10
is '!document.querySelector("[data-activity-countdown]") && !!document.querySelector("[data-activity-step-time]")'
state_release retrying-countdown
says 'Done in'

state_reach compacting >/dev/null
at_step compacting
says 'Compacting the conversation'
state_release compacting

# Ends: the duration alone, until the next turn begins.
state_reach turn-done >/dev/null
at_step done
[[ "$(q "$row.innerText.trim()")" == *"Done in 2s" ]]
icon_is done
covered_at_sizes turn-done
CS_NAME=turn-done CS_SID="$(_cs_sid turn-done)" _cs_send 'write hold=text'
hold wait text --session "$(_cs_sid turn-done)" --timeout 30
scripts/ui until "$row?.dataset.activityStep === 'writing'" --timeout 10
is "!$row.innerText.includes('Done in')"
hold release all --session "$(_cs_sid turn-done)"
says 'Done in'

state_reach stopped-mid-text >/dev/null
at_step stopped
says 'Stopped after'
icon_is none

state_reach failed-turn >/dev/null
at_step failed
says 'Failed after'
icon_is none

state_reach local-command >/dev/null
is "!$row"

state_reach crashed >/dev/null
is "!$row"

# A task running on after the turn: the spinner while the session runs, the still dot once it is idle.
state_reach subagent-running >/dev/null
says '1 task running in the background'
icon_is spinner
state_release subagent-running

state_reach background-idle >/dev/null
says '1 task running in the background'
icon_is still
no_spinner
covered_at_sizes background-idle
state_release background-idle

# A reload while the reply streams: the next line races the page's snapshot, and the row keeps the turn's start.
sid="$(_cs_sid reloaded-mid-turn)"
CS_NAME=reloaded-mid-turn _cs_open "$sid"
CS_NAME=reloaded-mid-turn CS_SID="$sid" _cs_send 'write hold=@all'
n=1
while :; do
  hold wait "@$n" --session "$sid" --timeout 10 >/dev/null
  if is "$(_cs_live_block 'Echo: w')"; then break; fi
  hold release "@$n" --session "$sid" >/dev/null
  n=$((n + 1))
  (( n < 40 ))
done
scripts/ui until "$secs >= 3" --timeout 10
since="$(q "$row.dataset.activityTurnSince")"
scripts/ui js --body 'window.__csOld = true; setTimeout(() => location.reload(), 0); return true' >/dev/null
hold release "@$n" --session "$sid" >/dev/null
scripts/ui until '!window.__csOld' --timeout 15
CS_NAME=reloaded-mid-turn _cs_open "$sid"
scripts/ui wait '[data-activity]' --timeout 10
[[ "$(step)" == writing ]]
[[ "$(q "$row.dataset.activityTurnSince")" == "$since" ]]
hold release all --session "$sid"
says 'Done in' 15
