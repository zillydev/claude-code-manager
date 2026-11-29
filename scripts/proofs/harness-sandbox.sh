#!/usr/bin/env bash
# Proof: the copy keeps to itself: nothing an earlier proof left, a --keep-state restart keeps its config dir and web storage, a plain one starts clean, stop quits through the app's quit path, and without CM_CLAUDE_BIN a Claude Code Terminal tab starts no claude and says why.
# fixture: scripts/fork-fixture.sh
set -euo pipefail

refusal='The agent copy starts Claude Code only with CM_CLAUDE_BIN and a sandbox, or in the real-claude lane (scripts/agent-app.sh --real-claude)'
row() { printf '[data-session-id="%s"]' "$(python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("6f6b5e2a-8a51-4a4e-9a7e-0f0f0f0f0f0f"), "session-" + sys.argv[1]))' "$1")"; }
# The terminal's rows wrap a long line anywhere, so it is compared with its whitespace gone.
squeezed() { python3 -I -c 'import json, sys; print(json.dumps("".join(sys.argv[1].split())))' "$1"; }
shown_terminal='[...document.querySelectorAll(".xterm-rows")].filter((r) => r.offsetParent).map((r) => r.innerText).join("").replace(/\s+/g, "")'
config="$(scripts/agent-app.sh paths | sed -n 's/^config=//p')"
on_sandbox=(--sandbox "$PROOF_SANDBOX" --agy-sandbox "$PROOF_AGY_SANDBOX" --agy-home "$PROOF_AGY_HOME")
match_case='button[title="Match case"]'
sidebar_width='document.querySelector(".cursor-col-resize").previousElementSibling.offsetWidth'
status_file="$config/session-status.dev.json"

# Opens session A's find bar; prints whether Match case (find.opts in localStorage) is on.
match_case_on() {
  scripts/ui focus >/dev/null
  scripts/ui wait "$(row A)" --timeout 10 >/dev/null
  scripts/ui click "$(row A)" >/dev/null
  scripts/ui wait '[data-seg-id]' --timeout 10 >/dev/null
  scripts/ui key cmd+f >/dev/null
  scripts/ui wait "$match_case" --timeout 5 >/dev/null
  scripts/ui js "document.querySelector('$match_case').getAttribute('aria-pressed')"
}

# What the end of this proof leaves, a run before this one left too: none of it is here.
[[ "$(scripts/ui js --body 'return localStorage.getItem("harness.leftover") === null && (await indexedDB.databases()).every((d) => d.name !== "harness-leftover")')" == true ]]
[[ ! -e "$config/harness-leftover" ]]

# State in each place a restart can keep it: localStorage (Match case), the config dir (config.json's sidebar width
# and a file of the proof's own), and the status file, which only the app's quit path removes.
: >"$config/kept"
[[ "$(match_case_on)" == false ]]
scripts/ui click "$match_case"
scripts/ui key Escape
[[ "$(scripts/ui js "$sidebar_width")" == 320 ]]
at="$(scripts/ui js --body 'const r = document.querySelector(".cursor-col-resize").getBoundingClientRect(); return Math.round(r.left + r.width / 2) + "," + Math.round(r.top + r.height / 2)')"
scripts/ui drag "$at" "$((${at%,*} + 80)),${at#*,}" --steps 4
[[ "$(scripts/ui js "$sidebar_width")" == 400 ]]
scripts/ui js --body 'window.__ticks = 0; await window.__TAURI__.event.listen("activity-updated", () => __ticks++); return 1' >/dev/null
scripts/ui click 'button[title^="Settings"]'
scripts/ui click 'text=Publish session status'
scripts/ui key Escape
# The poller publishes after it broadcasts, so a second broadcast after the switch means the first tick published.
scripts/ui until '__ticks >= 2' --timeout 10
[[ -f "$status_file" ]]

scripts/agent-app.sh stop
[[ ! -e "$status_file" ]]
scripts/agent-app.sh start --keep-state "${on_sandbox[@]}"
[[ "$(match_case_on)" == true ]]
scripts/ui key Escape
[[ "$(scripts/ui js "$sidebar_width")" == 400 && -f "$config/kept" ]]

scripts/agent-app.sh restart "${on_sandbox[@]}"
[[ "$(match_case_on)" == false ]]
scripts/ui key Escape
[[ "$(scripts/ui js "$sidebar_width")" == 320 && ! -e "$config/kept" ]]

# Where scripts/prove names a stand-in, this copy runs without one.
if [[ -n "${CM_CLAUDE_BIN:-}" ]]; then
  env -u CM_CLAUDE_BIN scripts/agent-app.sh restart "${on_sandbox[@]}"
fi

scripts/ui focus
scripts/ui wait "$(row A)" --timeout 10
scripts/ui click "$(row A)"
scripts/ui key cmd+e
scripts/ui until "($shown_terminal).includes($(squeezed "[failed to start: $refusal]"))" --timeout 10
scripts/ui wait 'text=Starting claude…' --gone --timeout 5
[[ "$(scripts/ui js 'document.querySelectorAll(".xterm").length')" == 1 ]]

# For the next run to find gone.
scripts/ui js --body 'localStorage.setItem("harness.leftover", "1"); await new Promise((done) => { indexedDB.open("harness-leftover").onsuccess = done; }); return 1' >/dev/null
: >"$config/harness-leftover"
