#!/usr/bin/env bash
# Smoke: the installed agy in the agy lane. A new session's tab binds to the conversation agy makes, which the app
# lists under its real project and tails; a fork taken while agy holds the session is readable by the app and
# `ccm sessions` and resumes in agy under the same project; Global Find jumps to the reply; every agy ends when its
# tab closes. Run by scripts/smoke-real.sh agy.
set -euo pipefail
source scripts/smoke/lib.sh

AGY_ROOT="$(scripts/real-agy.sh root)"
dir="$SMOKE_STATE/lane/agy-smoke"
rm -rf "$dir"
mkdir -p "$dir"
dir="$(cd "$dir" && pwd -P)"
project="$(basename "$dir")"
tok="$(sentinel a)"
tok2="$(sentinel g)"

conversations() { find "$AGY_ROOT/conversations" -maxdepth 1 -name '*.db' -exec basename {} .db \; 2>/dev/null | sort; }
# agy may ask to trust a new folder before its prompt: the first option that trusts it, then its input line.
agy_ready() {
  local i
  for i in 1 2 3 4; do
    scripts/ui wait 'text=Starting agy…' --gone --timeout 30 >/dev/null
    term_until "/trust|\\? for shortcuts|Type your message|esc to|shift\\+tab|>\\s*$/im.test($TERM_TEXT)" 45
    case "$(shown_terminal)" in
      *[Tt]rust*) scripts/ui key Enter >/dev/null ;;
      *) return 0 ;;
    esac
  done
  say "agy never reached its prompt: $(shown_terminal | tail -5)"
  return 1
}
# The transcript shows a reply (not the prompt asking for it) holding $1.
reply_shown() {
  scripts/ui until "[...document.querySelectorAll('[data-msg-uuids]')].some((e) => e.innerText.includes('$1') && !/reply with/i.test(e.innerText))" --timeout "${2:-120}" >/dev/null
}
# The data-msg-uuids of the reply holding $1.
reply_uuid() {
  scripts/ui js "[...document.querySelectorAll('[data-msg-uuids]')].find((e) => e.innerText.includes('$1') && !/reply with/i.test(e.innerText))?.getAttribute('data-msg-uuids').split(' ')[0] ?? ''"
}
row_text() { scripts/ui js "document.querySelector('$(row "$1")').innerText"; }
real_project() {
  local text
  text="$(row_text "$1")"
  [[ "$text" == *"$project"* && "$text" != *"unknown"* ]] || { say "row of $1 names no project $project: $text"; return 1; }
}
# Some agy the app started is alive.
agy_running() {
  track_pids
  python3 -I - "$(cat "$SMOKE_STATE/app.pid")" <<'PY'
import subprocess, sys
app = int(sys.argv[1])
rows = {}
for line in subprocess.run(["ps", "-axo", "pid=,ppid=,command="], capture_output=True, text=True).stdout.splitlines():
    f = line.split(None, 2)
    rows[int(f[0])] = (int(f[1]), f[2] if len(f) > 2 else "")
def under(p):
    while p in rows and p != 1:
        if p == app:
            return True
        p = rows[p][0]
    return False
sys.exit(0 if any(under(p) and c.split()[0].rsplit("/", 1)[-1] == "antigravity" for p, (_, c) in rows.items()) else 1)
PY
}
# Waits up to 15 s for every agy the app started to end, as closing its only tab should leave it.
agy_gone() {
  local i
  for i in $(seq 60); do
    agy_running || return 0
    sleep 0.25
  done
  say "an agy is still running after its tab closed"
  return 1
}
ccm() { HOME="$SMOKE_OUT/ccm-home" target/debug/ccm --agy-root "$AGY_ROOT" "$@"; }

scripts/ui focus >/dev/null

say "1/3 new agy session, its real project, live tail"
before="$(conversations)"
scripts/ui key cmd+1 >/dev/null
scripts/ui click 'button[title="Start a session with…"]' >/dev/null
scripts/ui click 'text=New Agy session…' >/dev/null
scripts/ui click 'input[placeholder="paste a directory path…"]' >/dev/null
scripts/ui type "$dir" >/dev/null
scripts/ui key Enter >/dev/null
agy_ready
prompt "Reply with exactly one short sentence that includes the token $tok."
scripts/ui until "($TERM_TEXT).split('$tok').length > 2" --timeout 120 >/dev/null
sid="$(comm -13 <(printf '%s\n' "$before") <(conversations))"
[[ "$sid" =~ ^[0-9a-f-]{36}$ ]] || { say "expected one new conversation, found: $sid"; exit 1; }
agy_running
# The tab binds to the conversation in place, and its row is the one selected.
scripts/ui wait "$(row "$sid")" --timeout 20 >/dev/null
selected "$sid"
real_project "$sid"
show_manager
reply_shown "$tok" 30
uuid="$(reply_uuid "$tok")"
[[ -n "$uuid" ]]
show_terminal
prompt "Reply with one short sentence that includes the word tailcheck."
show_manager
scripts/ui until "[...document.querySelectorAll('[data-msg-uuids]')].some((e) => /tailcheck/i.test(e.innerText) && !/reply with/i.test(e.innerText))" --timeout 120 >/dev/null
real_project "$sid"
shot agy-1-live-tail

say "1/3 switch, reload, close and reopen the Terminal tab"
loaded="$(scripts/ui js 'performance.timeOrigin')"
scripts/ui js 'location.reload(), 1' >/dev/null
scripts/ui until "performance.timeOrigin > $loaded && !!document.querySelector('$(row "$sid")')" --timeout 30 >/dev/null
scripts/ui focus >/dev/null
scripts/ui click "$(row "$sid")" >/dev/null
selected "$sid"
show_terminal
scripts/ui wait 'text=Starting agy…' --gone --timeout 15 >/dev/null
[[ "$(scripts/ui js 'document.querySelectorAll(".xterm").length')" == 1 ]]
agy_running
close_terminal
scripts/ui wait 'text=[process exited]' --timeout 20 >/dev/null
agy_gone
scripts/ui click 'text=Restart' >/dev/null
agy_ready
close_terminal
# Restart shows once the CLI has exited: reopened the moment it can be.
scripts/ui wait '[data-terminal-restart]' --timeout 20 >/dev/null
scripts/ui click '[data-terminal-restart]' >/dev/null
scripts/ui wait 'text=Waiting for the last agy to exit…' --gone --timeout 20 >/dev/null
agy_ready
agy_running
shot agy-1-reopened

say "2/3 fork while agy holds the session"
show_manager
before="$(conversations)"
fork_from "$uuid"
scripts/ui until "document.querySelectorAll('[data-session-id]').length === 2" --timeout 20 >/dev/null
fork="$(comm -13 <(printf '%s\n' "$before") <(conversations))"
[[ "$fork" =~ ^[0-9a-f-]{36}$ ]] || { say "no fork in $AGY_ROOT/conversations: $fork"; exit 1; }
agy_running
selected "$fork"
real_project "$fork"
[[ "$(row_text "$fork")" == *"from "* ]] || { say "fork row: $(row_text "$fork")"; exit 1; }
reply_shown "$tok" 15
# Until it has turns of its own, the fork holds only copied ones, which ccm lists with --copies.
ccm sessions list --provider agy --copies --json | grep -q "\"id\": \"$fork\""
ccm session read "${fork:0:8}" | grep -q "$tok"
# The fork resumes in agy, answers in its own conversation, and keeps its project.
show_terminal
agy_ready
prompt "$tok2: reply with one short sentence that includes that token."
show_manager
reply_shown "$tok2"
real_project "$fork"
ccm session read "${fork:0:8}" | grep -q "$tok2"
ccm sessions list --provider agy --json | grep -q "\"id\": \"$fork\""
if ccm session read "${sid:0:8}" | grep -q "$tok2"; then say "the fork's follow-up landed in the source session"; exit 1; fi
shot agy-2-fork

say "3/3 global find jumps to the reply"
search_all "session:${sid:0:8} $tok"
click_hit assistant "$tok"
selected "$sid"
landed "$uuid"
shot agy-3-find

say "teardown: every agy ends with its tab"
for s in "$fork" "$sid"; do
  scripts/ui key cmd+1 >/dev/null
  scripts/ui click "$(row "$s")" >/dev/null
  selected "$s"
  show_terminal
  if [[ -z "$(scripts/ui js "document.querySelector('[data-terminal-restart]') ? 'x' : ''")" ]]; then
    close_terminal
    scripts/ui wait 'text=[process exited]' --timeout 20 >/dev/null
  fi
done
agy_gone
printf '%s\n' "$sid" "$fork" >>"$SMOKE_OUT/sessions"
