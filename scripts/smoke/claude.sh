#!/usr/bin/env bash
# Smoke: the installed claude in the lane. A new Haiku session's reply shows and tails, its Terminal tab survives a
# switch, a reload and a close/reopen race, a fork taken while claude holds the session resumes and answers, Global
# Find jumps to the reply, and every claude ends when its tab closes. Run by scripts/smoke-real.sh claude.
set -euo pipefail
source scripts/smoke/lib.sh

SB="$(scripts/real-claude.sh path)"
dir="$SMOKE_STATE/lane/smoke"
rm -rf "$dir"
mkdir -p "$dir"
dir="$(cd "$dir" && pwd -P)"
project_dir="$SB/projects/$(printf %s "$dir" | sed 's/[^A-Za-z0-9]/-/g')"
tok="$(sentinel c)"
tok2="$(sentinel f)"

# claude asks to trust each new folder and, on a sandbox whose settings claim() rewrote, to accept bypass mode.
tui_ready() {
  local i
  for i in 1 2 3 4; do
    scripts/ui until "/bypass permissions on|Yes, I trust this folder|Yes, I accept/.test($TERM_TEXT)" --timeout 45 >/dev/null
    case "$(shown_terminal)" in
      *"bypass permissions on"*) return 0 ;;
      *) scripts/ui key ArrowDown >/dev/null; scripts/ui key Enter >/dev/null ;;
    esac
  done
  say "claude never reached its prompt"
  return 1
}
# Waits for claude's reply (a ⏺ line) holding $1 in the visible terminal.
replied() { term_until "new RegExp('⏺[^\\\\n]*$1', 'i').test($TERM_TEXT)" 120; }
# The uuid of session $1's assistant message holding $2.
reply_uuid() {
  python3 -I - "$project_dir/$1.jsonl" "$2" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    e = json.loads(line)
    if e.get("type") == "assistant" and sys.argv[2] in json.dumps(e.get("message", {}).get("content", "")):
        print(e["uuid"])
        break
PY
}
sessions() { find "$project_dir" -maxdepth 1 -name '*.jsonl' -exec basename {} .jsonl \; 2>/dev/null | sort; }

read -r other other_cwd < <(scripts/lane-fixture.sh)
scripts/ui focus >/dev/null
scripts/ui wait "$(row "$other")" --timeout 15 >/dev/null

say "1/3 new session, reply, live tail"
scripts/ui click '[title="New Claude Code session"]' >/dev/null
scripts/ui click 'input[placeholder^="paste a directory path"]' >/dev/null
scripts/ui type "$dir" >/dev/null
scripts/ui key Enter >/dev/null
tui_ready
prompt "Reply with exactly one short sentence that includes the token $tok."
replied "$tok"
sid="$(sessions)"
[[ "$sid" =~ ^[0-9a-f-]{36}$ ]] || { say "expected one session in $project_dir, found: $sid"; exit 1; }
cli_for "$sid"
show_manager
scripts/ui wait "$(row "$sid")" --timeout 15 >/dev/null
selected "$sid"
[[ "$(scripts/ui js "document.querySelector('$(row "$sid")').innerText")" == *"$(basename "$dir")"* ]]
uuid="$(reply_uuid "$sid" "$tok")"
[[ -n "$uuid" ]]
scripts/ui wait "$(msg "$uuid")" --timeout 15 >/dev/null
# Tailed: the transcript is open while claude writes the next reply.
show_terminal
prompt "Reply with one short sentence that includes the word tailcheck."
show_manager
scripts/ui until "[...document.querySelectorAll('[data-msg-uuids]')].some((e) => /tailcheck/i.test(e.innerText) && !e.innerText.includes('Reply with one short'))" --timeout 120 >/dev/null
shot claude-1-live-tail

say "1/3 switch, reload, close and reopen the Terminal tab"
scripts/ui click "$(row "$other")" >/dev/null
selected "$other"
scripts/ui click "$(row "$sid")" >/dev/null
selected "$sid"
show_terminal
scripts/ui wait 'text=Starting claude…' --gone --timeout 10 >/dev/null
term_until "($TERM_TEXT).includes('bypass permissions on')"
# A new page finds the running claude and repaints it into a fresh xterm.
loaded="$(scripts/ui js 'performance.timeOrigin')"
scripts/ui js 'location.reload(), 1' >/dev/null
scripts/ui until "performance.timeOrigin > $loaded && !!document.querySelector('$(row "$sid")')" --timeout 30 >/dev/null
scripts/ui focus >/dev/null
scripts/ui click "$(row "$sid")" >/dev/null
selected "$sid"
show_terminal
scripts/ui wait 'text=Starting claude…' --gone --timeout 15 >/dev/null
term_until "($TERM_TEXT).includes('bypass permissions on')"
[[ "$(scripts/ui js 'document.querySelectorAll(".xterm").length')" == 1 ]]
close_terminal
scripts/ui wait 'text=[process exited]' --timeout 15 >/dev/null
cli_gone "$sid"
# Reopened at once, and again straight after a close: the new claude must not wait on the old one forever.
scripts/ui click 'text=Restart' >/dev/null
tui_ready
cli_for "$sid"
close_terminal
# Restart shows once the CLI has exited: reopened the moment it can be.
scripts/ui wait '[data-terminal-restart]' --timeout 20 >/dev/null
scripts/ui click '[data-terminal-restart]' >/dev/null
scripts/ui wait 'text=Waiting for the last claude to exit…' --gone --timeout 20 >/dev/null
scripts/ui wait 'text=Starting claude…' --gone --timeout 20 >/dev/null
tui_ready
cli_for "$sid"
shot claude-1-reopened

say "2/3 fork while claude holds the session"
show_manager
before="$(sessions)"
fork_from "$uuid"
scripts/ui until "document.querySelectorAll('[data-session-id]').length === 3" --timeout 15 >/dev/null
fork="$(comm -13 <(printf '%s\n' "$before") <(sessions))"
[[ "$fork" =~ ^[0-9a-f-]{36}$ ]] || { say "no fork file in $project_dir: $fork"; exit 1; }
cli_for "$sid"
selected "$fork"
fork_row="$(scripts/ui js "document.querySelector('$(row "$fork")').innerText")"
[[ "$fork_row" == *"$(basename "$dir")"* && "$fork_row" == *"from "* ]] || { say "fork row: $fork_row"; exit 1; }
scripts/ui wait "$(msg "$uuid")" --timeout 10 >/dev/null
# The fork resumes in the real claude and answers in its own file, leaving the source's alone.
show_terminal
tui_ready
cli_for "$fork"
prompt "$tok2: reply with one short sentence that includes that token."
replied "$tok2"
grep -q "$tok2" "$project_dir/$fork.jsonl"
if grep -q "$tok2" "$project_dir/$sid.jsonl"; then say "the fork's follow-up landed in the source session"; exit 1; fi
show_manager
scripts/ui until "[...document.querySelectorAll('[data-msg-uuids]')].some((e) => e.innerText.includes('$tok2') && !e.innerText.includes('reply with one short'))" --timeout 20 >/dev/null
HOME="$SMOKE_OUT/ccm-home" target/debug/ccm --root "$SB" sessions list --json | grep -q "\"id\": \"$fork\""
shot claude-2-fork

say "3/3 global find jumps to the reply"
search_all "session:${sid:0:8} $tok"
click_hit assistant "$tok"
selected "$sid"
landed "$uuid"
# The source's fork marker names what the fork went on to ask, within one poller tick of claude writing it.
scripts/ui until "[...document.querySelectorAll('*')].some((e) => e.children.length < 3 && /forked from here/i.test(e.textContent) && e.parentElement?.innerText.includes('$tok2'))" --timeout 8 >/dev/null
shot claude-3-find

say "teardown: every claude ends with its tab"
for s in "$fork" "$sid"; do
  scripts/ui key cmd+1 >/dev/null
  scripts/ui click "$(row "$s")" >/dev/null
  selected "$s"
  show_terminal
  close_terminal
  scripts/ui wait 'text=[process exited]' --timeout 15 >/dev/null
  cli_gone "$s"
done
printf '%s\n' "$sid" "$fork" "$other" >>"$SMOKE_OUT/sessions"
