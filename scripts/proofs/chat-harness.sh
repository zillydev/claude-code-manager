#!/usr/bin/env bash
# Proof: every registry state whose scenario is built is reached and released (the Terminal tab waiting on a closing chat host starts no second claude), and its covered (at three sizes), no_raw_json (where a tool call is drawn) and listed reload checks agree with known-faults; the clean cases pass; a paste and a drop reach the composer; a copy without CM_CLAUDE_BIN refuses a chat in the composer.

# fixture: scripts/proofs/lib/states-fixture.sh
# agy-fixture: scripts/agy-fixture.sh
# config: {"sessions":{"chatPaneEnabled":true}}
set -euo pipefail
source scripts/chat-states.sh
source scripts/proofs/lib/chat-checks.sh

box='[data-chat-composer] textarea'
scripts/ui focus

# reach NAME: 0 once held, 3 when its scenario or the app it needs is not there yet (the registry's exit 2 naming it), else fails.
reach() {
  local err rc=0
  err="$(state_reach "$1" 2>&1 >/dev/null)" || rc=$?
  if [[ $rc -eq 2 && ( "$err" == *"needs scenario"* || "$err" == *"needs app"* ) ]]; then echo "not reachable yet: $err"; return 3; fi
  [[ $rc -eq 0 ]] || { echo "state $1 (exit $rc): $err" >&2; return 1; }
}
# The window's size, once the pane has settled into it, as scripts/pane snaps it.
resize() { scripts/ui resize "$1" "$2"; [[ "$(python3 scripts/proofs/lib/pane_lib.py page "paneSettle($1)")" == true ]]; }
sid_of() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("5c1a7e0d-2b4f-4c8e-9a3d-7e7e7e7e7e7e"), sys.argv[1]))' "$1"; }

# known-faults' states and checks for a state, once each: "STATE[@WxH] CHECK".
known_lines() { grep -v '^#' scripts/proofs/lib/known-faults | awk -v s="$1" 'NF { split($1, a, "@"); if (a[1] == s) print $1, $2 }' | sort -u; }
tool_drawn() { [[ "$(python3 scripts/proofs/lib/pane_lib.py page 'paneToolBlocks().length')" != 0 ]]; }

# Each state once, as scripts/pane takes it, widest to narrowest: covered at every size and no_raw_json where a tool
# call is drawn agree with known-faults (a new fault, or a listed one gone, fails), and so does reload where it is listed.
resize 1400 900
for s in $(state_list); do
  rc=0
  reach "$s" || rc=$?
  [[ $rc -eq 3 ]] && continue
  [[ $rc -eq 0 ]]
  if tool_drawn; then chat_expect "$s" chat_check_no_raw_json chat_check_no_raw_json; fi
  for size in 1400x900 1000x520 700x600; do
    resize "${size%x*}" "${size#*x}"
    chat_expect "$s@$size" covered scripts/ui check covered
  done
  resize 1400 900
  case $s in
    # No live tool block leaves no_raw_json nothing to judge.
    text-mid-sentence) rc=0; chat_check_no_raw_json || rc=$?; [[ $rc -eq 2 ]] ;;
    # The card passes as drawn; with raw JSON planted as its summary it fails.
    input-bash)
      chat_check_no_raw_json
      scripts/ui js --body 'document.querySelector("[data-chat-block=tool][data-chat-live]").nextElementSibling.textContent = "{\"command\": \"echo"; return true'
      rc=0; chat_check_no_raw_json >/dev/null || rc=$?; [[ $rc -eq 1 ]]
      ;;
  esac
  state_release "$s"
  if known_lines "$s" | grep -q ' chat_check_reload$'; then chat_expect "$s" chat_check_reload chat_check_reload "$(sid_of "$s")"; fi
  # A stopped turn reloads as it streamed.
  if [[ $s == stopped-mid-text ]]; then chat_check_reload "$(sid_of "$s")"; fi
done

# A paste fills the composer; a drop reaches it carrying its file (what the composer does with it is piece images').
reach history
scripts/ui wait "$box" --timeout 10
scripts/ui js --body 'window.__dropped = []; document.querySelector("[data-chat-composer] textarea").addEventListener("drop", (e) => window.__dropped.push(...[...e.dataTransfer.files].map((f) => f.name)), true); return true'
scripts/ui paste "$box" --text 'pasted into the composer'
scripts/ui until 'document.querySelector("[data-chat-composer] textarea").value === "pasted into the composer"' --timeout 5
png="$(sed -n 's/^state=//p' <<<"$(scripts/agent-app.sh paths)")/chat-harness-drop.png"
python3 -c 'import sys; from PIL import Image; Image.new("RGB", (8, 8), "red").save(sys.argv[1])' "$png"
scripts/ui drop "$box" --file "$png"
scripts/ui until 'window.__dropped.includes("chat-harness-drop.png")' --timeout 5
scripts/ui click "$box"
scripts/ui key cmd+a
scripts/ui key Backspace
state_release history

# Without a stand-in the composer refuses, in the words the Terminal tab uses.
env -u CM_CLAUDE_BIN scripts/agent-app.sh restart --sandbox "$PROOF_SANDBOX" --agy-sandbox "$PROOF_AGY_SANDBOX" --agy-home "$PROOF_AGY_HOME" --config "$PROOF_CONFIG"
sid="$(scripts/chat-fixture.sh "$PROOF_SANDBOX")"
scripts/ui focus
scripts/ui wait "[data-session-id=\"$sid\"]" --timeout 10
scripts/ui click "[data-session-id=\"$sid\"]"
scripts/ui wait "$box" --timeout 10
scripts/ui click "$box"
scripts/ui type 'hello there'
scripts/ui key Enter
scripts/ui wait '[data-chat-error]' --timeout 10
[[ "$(scripts/ui js 'document.querySelector("[data-chat-error] > span").firstChild.textContent')" == "Your message wasn't sent. It's back in the box." ]]
[[ "$(scripts/ui js 'document.querySelector("[data-chat-error-detail]").innerText')" == "The agent copy starts Claude Code only with CM_CLAUDE_BIN and a sandbox, or in the real-claude lane (scripts/agent-app.sh --real-claude)" ]]
scripts/ui until "document.querySelector('$box')?.value === 'hello there'" --timeout 5
