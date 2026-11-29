#!/usr/bin/env bash
# Proof: the chip names the model and effort Claude applies; ⌥P's menu ticks the row the settings name (a listed model's full id ticks its listed row), keeps its height whichever row is highlighted, a number or Enter saves that model with the effort its row shows (never max) as the default and switches the session in one keystroke, keeping every other key in settings.json, while This session only and ← / → write nothing; /effort's Enter saves the effort alone; a switch mid-reply lands under it; a host that comes back (crash, reload) starts on the pick and writes no line; a /model run in the Terminal tab becomes the pick; a start screen keeps its pick; a save that fails says so; /fast, ⌥O and ⌥T say where; ⌥P from the transcript and over a waiting card; a pick Claude no longer has falls back to the default so Retry is answered; a plan-mode default is kept.
# fixture: scripts/proofs/lib/states-fixture.sh
# clock: wall
# config: {"sessions":{"chatPaneEnabled":true}}
set -euo pipefail
source scripts/chat-states.sh
source scripts/proofs/lib/chat-checks.sh
source scripts/proofs/lib/expect.sh

SETTINGS="$PROOF_SANDBOX/settings.json"
printf '%s\n' '{"model": "opus", "theme": "dark", "modelSettings": {"claude-sonnet-5-5": {"effortLevel": "xhigh"}}}' > "$SETTINGS"

box='[data-chat-composer] textarea'
menu='[data-chat-menu="model"]'
q() { scripts/ui js "$1"; }
chip_is() { scripts/ui until "document.querySelector('[data-chat-model]')?.innerText.trim() === $(_cs_js "$1")" --timeout "${2:-10}"; }
chip() { q "document.querySelector('[data-chat-model]')?.innerText.trim()"; }
active() { q "document.querySelector('$menu [data-model-row][data-active]')?.dataset.modelRow ?? ''"; }
current() { q "document.querySelector('$menu [data-model-row][data-current]')?.dataset.modelRow ?? ''"; }
shown() { q "document.querySelector('$menu [data-effort-level][data-shown]')?.dataset.effortLevel ?? ''"; }
digit() { q "document.querySelector('$menu [data-model-row=\"$1\"]').dataset.digit"; }
open_menu() { scripts/ui key alt+p; scripts/ui wait "$menu [data-model-row]" --timeout 5; }
menu_gone() { scripts/ui wait "$menu" --gone --timeout 5; }
box_is() { scripts/ui until "$(_cs_box_is "$1")" --timeout 5; }
clear_box() { scripts/ui click "$box"; scripts/ui key cmd+a; scripts/ui key Backspace; }
send() { scripts/ui click "$box"; scripts/ui type "$1"; scripts/ui key Enter; }
settled() { scripts/ui until "$_cs_idle_mark && $(_cs_settled "$1")" --timeout 20; }
refusal_says() { scripts/ui until "$(_cs_refusal "$1")" --timeout 10; }
# A value of settings.json, as JSON ('' when the file is not JSON).
setting() { python3 -I -c 'import json, sys
try: v = json.load(open(sys.argv[1]))
except ValueError: print(""); sys.exit()
for k in sys.argv[2:]: v = v.get(k) if isinstance(v, dict) else None
print(json.dumps(v))' "$SETTINGS" "$@"; }
keys() { python3 -I -c 'import json, sys; print(",".join(json.load(open(sys.argv[1]))))' "$SETTINGS"; }
file_of() { find "$PROOF_SANDBOX/projects" -name "$1.jsonl" | head -1; }
# The `/model` command turns a session file holds.
model_turns() { grep -c '<command-name>/model</command-name>' "$(file_of "$1")" || true; }
# The last assistant line's model and effort in a session file.
last_reply() { python3 -I -c 'import json, sys
r = [json.loads(l) for l in open(sys.argv[1]) if "\"assistant\"" in l]
r = [l for l in r if l.get("type") == "assistant" and l["message"]["model"] != "<synthetic>"][-1]
print(r["message"]["model"], r.get("effort"))' "$(file_of "$1")"; }
# A save lands on disk a moment after the key that made it: the file is read until `$@` holds, a bounded number of times.
until_file() {
  local _
  for _ in $(seq 400); do "$@" && return 0; done
  echo "chat-model: settings.json never came to hold: $*" >&2
  return 1
}
holds() { [[ "$(setting "${@:2}")" == "$1" ]]; }

scripts/ui focus
scripts/ui resize 1400 900

# 1. The chip reads what the first host applies: the file's opus at Opus's own effort.
sid="$(_cs_sid history)"
CS_SID="$sid" _cs_open
send 'one'
settled 'Echo: one'
chip_is 'opus-5-5 · medium'

# 2. ⌥P ticks Opus, not Default, though both resolve to Opus 5.5; ↓ shows Sonnet's saved xhigh and changes nothing.
before="$(cat "$SETTINGS")"
scripts/ui click "$box"
open_menu
[[ "$(current)" == opus && "$(active)" == opus && "$(shown)" == medium ]]
scripts/ui key ArrowDown
[[ "$(active)" == sonnet && "$(shown)" == xhigh ]]
# Haiku, with no saved effort, reads "Its default" after its levels: on one line at 700x600, ending inside the row.
scripts/ui resize 700 600
scripts/ui key ArrowDown
[[ "$(active)" == haiku && -z "$(shown)" ]]
[[ "$(q "(() => { const row = document.querySelector('[data-model-effort]'), end = row.getBoundingClientRect().right - parseFloat(getComputedStyle(row).paddingRight); return row.innerText.includes('Its default') && [...row.children].every((c) => c.getBoundingClientRect().right <= end + 0.5 && (c.scrollWidth <= c.clientWidth || getComputedStyle(c).textOverflow === 'ellipsis')); })()")" == true ]]
scripts/ui resize 1400 900
scripts/ui key ArrowUp
[[ "$(chip)" == 'opus-5-5 · medium' && "$(cat "$SETTINGS")" == "$before" ]]
scripts/ui key Escape
menu_gone
# With text in the box, Sonnet's number picks it in one keystroke: saved with the effort its row showed, switched.
scripts/ui type 'keep me'
open_menu
scripts/ui key "$(digit sonnet)"
menu_gone
box_is 'keep me'
chip_is 'sonnet-5-5 · xhigh'
scripts/ui until "$(_cs_settled '/model sonnet')" --timeout 10
until_file holds '"sonnet"' model
[[ "$(setting modelSettings)" == '{"claude-sonnet-5-5": {"effortLevel": "xhigh"}}' ]]
[[ "$(keys)" == model,theme,modelSettings ]]
clear_box

# 3. ← steps the effort shown and applies nothing; Tab and Enter switch this session alone and write nothing.
open_menu
scripts/ui key ArrowLeft
[[ "$(shown)" == high && "$(chip)" == 'sonnet-5-5 · xhigh' ]]
scripts/ui key Escape
menu_gone
[[ "$(chip)" == 'sonnet-5-5 · xhigh' ]]
after2="$(cat "$SETTINGS")"
open_menu
scripts/ui key ArrowLeft
scripts/ui key Tab
scripts/ui wait '[data-model-session][data-focused]' --timeout 5
[[ "$(q "document.querySelector('[data-model-keys]').innerText")" == 'A number or Enter switches this session only'* ]]
scripts/ui key Enter
chip_is 'sonnet-5-5 · high'
[[ "$(cat "$SETTINGS")" == "$after2" ]]
open_menu
scripts/ui key alt+p
menu_gone
expect_exit 1 scripts/ui wait "$menu" --timeout 1

# 4. Enter saves the effort the row shows: this session's chosen high over Sonnet's saved xhigh, with no new /model turn.
turns="$(model_turns "$sid")"
open_menu
[[ "$(active)" == sonnet && "$(shown)" == high ]]
scripts/ui key Enter
menu_gone
until_file holds '"high"' modelSettings claude-sonnet-5-5 effortLevel
[[ "$(setting model)" == '"sonnet"' && "$(setting modelSettings claude-sonnet-5-5 effortLevel)" == '"high"' && "$(setting theme)" == '"dark"' ]]
[[ "$(chip)" == 'sonnet-5-5 · high' && "$(model_turns "$sid")" == "$turns" ]]

# 5. A switch mid-tool, for this session only: the reply stays one, the /model turn lands under it.
after4="$(cat "$SETTINGS")"
send 'tool bash hold=running'
_cs_hold wait running --session "$sid" --timeout 30
scripts/ui click "$box"
open_menu
scripts/ui key ArrowDown
[[ "$(active)" == haiku && "$(shown)" == high ]]
scripts/ui key Tab
scripts/ui key Enter
menu_gone
_cs_hold release all --session "$sid"
settled 'Done: the bash call answered.'
scripts/ui until "$(_cs_settled '/model haiku')" --timeout 10
[[ "$(q '(() => { const t = document.querySelector(".chat-scroller").innerText; return t.lastIndexOf("/model haiku") > t.lastIndexOf("Done: the bash call answered."); })()')" == true ]]
chat_check_reload "$sid"
chip_is 'haiku-5-5 · high'
[[ "$(cat "$SETTINGS")" == "$after4" ]]

# 6. /effort sent bare opens the menu on the effort, sends nothing; Enter on its row saves the effort alone.
rows="$(_cs_rows)"
send '/effort'
scripts/ui wait "$menu [data-model-row]" --timeout 5
[[ "$(active)" == haiku && "$(_cs_rows)" == "$rows" ]]
scripts/ui key ArrowLeft
scripts/ui key ArrowLeft
scripts/ui key Enter
chip_is 'haiku-5-5 · low'
until_file holds '"low"' modelSettings claude-haiku-5-5 effortLevel
[[ "$(model_turns "$sid")" == 2 ]]
[[ "$(setting model)" == '"sonnet"' && "$(setting modelSettings)" == '{"claude-sonnet-5-5": {"effortLevel": "high"}, "claude-haiku-5-5": {"effortLevel": "low"}}' ]]
after6="$(cat "$SETTINGS")"
send '/effort medium'
chip_is 'haiku-5-5 · medium'
[[ "$(cat "$SETTINGS")" == "$after6" ]]

# 7. A crash, then a message: the host comes back on Haiku at medium from its start flags and writes no line.
send 'crash'
scripts/ui until "$(_cs_failure crash 'Claude stopped unexpectedly')" --timeout 15
send 'after the crash'
settled 'Echo: after the crash'
[[ "$(last_reply "$sid")" == 'claude-haiku-5-5 medium' && "$(model_turns "$sid")" == 2 ]]

# 8. A reload keeps the chip; with the host crashed, the chip reads the pick, and the next message is answered on it.
_cs_reload
CS_SID="$sid" _cs_open
chip_is 'haiku-5-5 · medium'
send 'crash'
scripts/ui until "$(_cs_failure crash 'Claude stopped unexpectedly')" --timeout 15
chip_is 'haiku-5-5 · medium'
send 'after the reload'
settled 'Echo: after the reload'
[[ "$(last_reply "$sid")" == 'claude-haiku-5-5 medium' ]]
# A typed /model, then /effort's choice stamped after it: the pick keeps both, and the host after a crash starts on both.
send '/model sonnet'
scripts/ui until "document.querySelector('[data-chat-model]')?.innerText.startsWith('sonnet-5-5')" --timeout 10
send '/effort'
scripts/ui wait "$menu [data-model-row]" --timeout 5
CS_NAME=model _cs_model_effort_to high
scripts/ui key Enter
chip_is 'sonnet-5-5 · high'
send 'crash'
scripts/ui until "$(_cs_failure crash 'Claude stopped unexpectedly')" --timeout 15
send 'after the effort'
settled 'Echo: after the effort'
[[ "$(last_reply "$sid")" == 'claude-sonnet-5-5 high' ]]

# 9. With no host, the lines the TUI's picker writes, stamped now: the chip follows them and the next host starts there.
send 'crash'
scripts/ui until "$(_cs_failure crash 'Claude stopped unexpectedly')" --timeout 15
python3 -I - "$(file_of "$sid")" <<'PY'
import json, sys, uuid
from datetime import datetime, timezone
path = sys.argv[1]
last = [json.loads(l) for l in open(path)][-1]
now = datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
base = {k: last[k] for k in ("sessionId", "cwd", "version") if k in last} | {"isSidechain": False, "userType": "external",
        "entrypoint": "cli", "timestamp": now}
parent = last["uuid"]
lines = []
def add(body):
    global parent
    u = str(uuid.uuid4())
    lines.append({**base, "parentUuid": parent, **body, "uuid": u})
    parent = u
caveat = ("<local-command-caveat>The command below was run directly in Claude Code, not sent to you as a request, and its "
          "output goes straight to the user. It's recorded here as context for later messages.</local-command-caveat>")
add({"type": "user", "message": {"role": "user", "content": caveat}, "isMeta": True})
add({"type": "user", "message": {"role": "user", "content": "<command-name>/model</command-name>\n            "
     "<command-message>model</command-message>\n            <command-args></command-args>"}})
add({"type": "user", "message": {"role": "user", "content": "<local-command-stdout>Set model to `Sonnet 5.5` for this session "
     "only with `high` effort</local-command-stdout>"}})
add({"type": "user", "message": {"role": "user", "content": "from the terminal"}})
add({"type": "assistant", "message": {"model": "claude-sonnet-5-5", "id": "msg_tui", "type": "message", "role": "assistant",
     "content": [{"type": "text", "text": "Answered in the terminal."}], "stop_reason": "end_turn", "stop_sequence": None},
     "effort": "high", "perTurnEffort": "high"})
with open(path, "a") as f:
    for l in lines:
        f.write(json.dumps(l) + "\n")
PY
scripts/ui until "$(_cs_settled 'Answered in the terminal.')" --timeout 15
chip_is 'sonnet-5-5 · high'
send 'after the terminal'
settled 'Echo: after the terminal'
[[ "$(last_reply "$sid")" == 'claude-sonnet-5-5 high' ]]

# 10. A new session: the saves dropped the folder's cached defaults; its first message is answered on the saved default.
draft="$(_cs_sid history-draft)"
CS_SID="$draft" _cs_open
chip_is 'Default model'
_cs_new_session
scripts/ui wait '[data-new-session]' --timeout 10
chip_is 'Default model'
scripts/ui click "$box"
open_menu
[[ -z "$(current)" && -z "$(active)" ]]
scripts/ui key Enter
scripts/ui wait "$menu" --timeout 2
scripts/ui key Escape
menu_gone
send 'first on the default'
settled 'Echo: first on the default'
first="$(basename "$(grep -l 'first on the default' -r "$PROOF_SANDBOX/projects" | head -1)" .jsonl)"
[[ "$(last_reply "$first")" == 'claude-sonnet-5-5 high' ]]
_cs_new_session
scripts/ui wait '[data-new-session]' --timeout 10
chip_is 'sonnet-5-5 · high'
# A session with no host reads the folder's defaults afresh each time it is shown: the host's report, then an editor's save.
CS_SID="$draft" _cs_open
scripts/ui wait '[data-new-session]' --gone --timeout 10
chip_is 'sonnet-5-5 · high'
touch "$SETTINGS"
CS_SID="$sid" _cs_open
CS_SID="$draft" _cs_open
chip_is 'Default model'
_cs_new_session
scripts/ui wait '[data-new-session]' --timeout 10

# 11. Five numbered rows and More models (1); Enter on it shows Haiku 4.5, whose This session only waits with the folder;
# the chip and the reply's header name it without its date.
scripts/ui click "$box"
open_menu
[[ "$(digit claude-opus-4-6)" == 5 && "$(q "document.querySelector('[data-model-more]').innerText")" == 'More models (1)' ]]
[[ "$(q "!!document.querySelector('[data-model-row=\"claude-haiku-4-5-20251001\"]')")" == false ]]
CS_NAME=model _cs_model_to more
[[ "$(q "!!document.querySelector('[data-model-session]')")" == false ]]
scripts/ui key Enter
scripts/ui wait "[data-model-row=\"claude-haiku-4-5-20251001\"][data-active]" --timeout 5
[[ "$(q "document.querySelector('$menu').innerText.includes('Haiku 4.5 has no effort setting')")" == true ]]
scripts/ui click '[data-model-row="claude-haiku-4-5-20251001"] [data-model-session]'
menu_gone
chip_is 'haiku-4-5'
CS_SID="$sid" _cs_open
_cs_new_session
scripts/ui wait '[data-new-session]' --timeout 10
chip_is 'haiku-4-5'
send 'on haiku four five'
settled 'Echo: on haiku four five'
chip_is 'haiku-4-5'
[[ "$(q "[...document.querySelectorAll('[data-turn-head]')].at(-1).innerText.split(/\\s+/)[0]")" == haiku-4-5 ]]
[[ "$(setting model)" == '"sonnet"' ]]

# 12. Max, on step 10's session: the max line; Enter saves Opus and no effort for it, and runs this session at max.
CS_SID="$first" _cs_open
chip_is 'sonnet-5-5 · high'
scripts/ui click "$box"
open_menu
scripts/ui key ArrowUp
[[ "$(active)" == opus ]]
CS_NAME=model _cs_model_effort_to max
scripts/ui wait '[data-model-max]' --timeout 5
scripts/ui key Enter
chip_is 'opus-5-5 · max'
until_file holds '"opus"' model
[[ "$(setting modelSettings)" == '{"claude-sonnet-5-5": {"effortLevel": "high"}, "claude-haiku-5-5": {"effortLevel": "low"}}' ]]
expect_exit 1 grep -q max "$SETTINGS"

# 13. A save that fails: the session still switches, the file is left as it was, the notice says both.
cp -p "$SETTINGS" "$SETTINGS.kept"
printf '{' > "$SETTINGS"
open_menu
scripts/ui key "$(digit haiku)"
menu_gone
chip_is 'haiku-5-5 · max'
refusal_says "Switched this session, but couldn't save Haiku 5.5 as your default. Your Claude settings file couldn't be read as settings, so it was left as it is."
[[ "$(cat "$SETTINGS")" == '{' ]]
mv "$SETTINGS.kept" "$SETTINGS"

# 14. /model sent bare opens the menu and sends nothing.
rows="$(_cs_rows)"
send '/model'
scripts/ui wait "$menu [data-model-row]" --timeout 5
[[ "$(_cs_rows)" == "$rows" ]]
scripts/ui key Escape
menu_gone

# 15. /fast is refused with Go to Terminal, its text kept; ⌥O says the same with no button; ⌥T says where effort is.
send '/fast'
refusal_says 'Fast mode works only in the Terminal tab.'
[[ "$(q '[...document.querySelectorAll("[data-chat-refusal-action]")].map((b) => b.innerText).join(",")')" == 'Go to Terminal' ]]
box_is '/fast'
clear_box
scripts/ui key alt+o
refusal_says 'Fast mode works only in the Terminal tab.'
[[ "$(q 'document.querySelectorAll("[data-chat-refusal-action]").length')" == 0 ]]
scripts/ui key alt+t
refusal_says 'These models always think: lower the effort instead (⌥P).'

# 16. From the transcript ⌥P opens the menu and types nothing; a letter closes it into the box; a digit then is text.
saved16="$(cat "$SETTINGS")"
chip16="$(chip)"
scripts/ui click '.chat-scroller'
scripts/ui key alt+p
scripts/ui wait "$menu [data-model-row]" --timeout 5
box_is ''
scripts/ui type 'x'
menu_gone
scripts/ui type '2'
box_is 'x2'
[[ "$(chip)" == "$chip16" && "$(cat "$SETTINGS")" == "$saved16" ]]
clear_box

# 17. With a question waiting and its card focused, ⌥P opens the menu in the box; ⌃Enter picks there, answering nothing.
send 'ask me hold=ask'
_cs_card_ready
scripts/ui key shift+Tab
scripts/ui key alt+p
scripts/ui wait "$menu [data-model-row]" --timeout 5
[[ "$(q "document.activeElement === document.querySelector($(_cs_js "$box"))")" == true ]]
expect_exit 1 scripts/ui until 'document.body.innerText.includes("π")' --timeout 1
was="$(active)"
scripts/ui key ArrowDown
[[ "$(active)" != "$was" ]]
CS_NAME=model _cs_model_to opus
scripts/ui key ctrl+Enter
menu_gone
until_file holds '"opus"' model
chip_is 'opus-5-5 · max'
scripts/ui wait '[data-chat-slot="request"] [tabindex]' --timeout 5
CS_SID="$first" _cs_answer
scripts/ui until "$_cs_idle_mark" --timeout 20

# 18. Over the transcript, the menu covers no control's text at any size.
for st in model-menu model-menu-session model-menu-running; do
  state_reach "$st" >/dev/null
  for size in 1400x900 1000x520 700x600; do
    scripts/ui resize "${size%x*}" "${size#*x}"
    chat_expect "$st@$size" covered scripts/ui check covered
  done
  scripts/ui resize 1400 900
  state_release "$st"
done
scripts/ui resize 700 600
for st in model-menu-max model-menu-more model-menu-question; do
  state_reach "$st" >/dev/null
  chat_expect "$st@700x600" covered scripts/ui check covered
  state_release "$st"
done
scripts/ui resize 1400 900

# 19. A pick naming a model Claude no longer has: the turn fails, the pick drops its model, Retry is answered on the default.
CS_SID="$first" _cs_open
opus_turns="$(grep -c '<command-args>opus</command-args>' "$(file_of "$first")")"
send 'crash'
scripts/ui until "$(_cs_failure crash 'Claude stopped unexpectedly')" --timeout 15
q "localStorage.setItem('cm.model.$first', JSON.stringify({model: 'gone-model-9', at: Date.now()}))"
_cs_reload
CS_SID="$first" _cs_open
send 'on a gone model'
scripts/ui until "$(_cs_failure other 'This reply failed.')" --timeout 15
scripts/ui until "!JSON.parse(localStorage.getItem('cm.model.$first')).model" --timeout 10
scripts/ui click '[data-chat-failure-action="retry"]'
settled 'Echo: continue'
[[ "$(last_reply "$first")" == 'claude-opus-5-5 '* ]]
[[ "$(chip)" == opus-5-5* ]]
(( $(grep -c '<command-args>opus</command-args>' "$(file_of "$first")") > opus_turns ))
send 'once more'
settled 'Echo: once more'
[[ "$(q "JSON.parse(localStorage.getItem('cm.model.$first')).model ?? ''")" == '' ]]

# 20. A plan-mode default is kept: its own row, ticked; → Enter saves Sonnet's effort and writes opusplan back.
python3 -I -c 'import json, sys; p = sys.argv[1]; v = json.load(open(p)); v["model"] = "opusplan"; open(p, "w").write(json.dumps(v, indent=2) + "\n")' "$SETTINGS"
_cs_new_session
scripts/ui wait '[data-new-session]' --timeout 10
send 'on plan mode'
settled 'Echo: on plan mode'
chip_is 'sonnet-5-5 · high'
scripts/ui click "$box"
open_menu
[[ "$(current)" == opusplan && "$(active)" == opusplan && "$(shown)" == high ]]
[[ "$(q "document.querySelector('[data-model-row=\"opusplan\"]').hasAttribute('data-custom')")" == true ]]
[[ "$(q "document.querySelector('[data-model-row=\"opusplan\"]').innerText")" == *'Opus Plan Mode'* ]]
scripts/ui key ArrowRight
scripts/ui key Enter
chip_is 'sonnet-5-5 · xhigh'
until_file holds '"xhigh"' modelSettings claude-sonnet-5-5 effortLevel
[[ "$(setting model)" == '"opusplan"' && "$(setting modelSettings claude-sonnet-5-5 effortLevel)" == '"xhigh"' && "$(setting theme)" == '"dark"' ]]

# 21. A pick naming a listed model by its full id, as rule 2 takes it from `haiku (claude-haiku-5-5)` while no list is
# known: answered on Haiku 5.5, and the menu ticks the listed Haiku 5.5 with no Custom model row beside it.
plan="$(basename "$(grep -l 'on plan mode' -r "$PROOF_SANDBOX/projects" | head -1)" .jsonl)"
send 'crash'
scripts/ui until "$(_cs_failure crash 'Claude stopped unexpectedly')" --timeout 15
q "localStorage.setItem('cm.model.$plan', JSON.stringify({model: 'claude-haiku-5-5', at: Date.now()}))"
_cs_reload
CS_SID="$plan" _cs_open
send 'on the full id'
settled 'Echo: on the full id'
[[ "$(last_reply "$plan")" == 'claude-haiku-5-5 '* ]]
scripts/ui click "$box"
open_menu
[[ "$(current)" == haiku && "$(active)" == haiku ]]
[[ "$(q "document.querySelectorAll('$menu [data-custom]').length")" == 0 ]]
[[ "$(q "document.querySelector('$menu').innerText.includes('Custom model')")" == false ]]

# 22. The menu's top and height, and every row's height, stay the same whichever row a real pointer highlights: a model
# with effort, one without, "More models".
geometry() { q "(() => { const m = document.querySelector('$menu').getBoundingClientRect(); return m.top + ' ' + m.height; })()"; }
row_heights() { q "[...new Set([...document.querySelectorAll('$menu [data-model-row], $menu [data-model-more]')].map((e) => e.getBoundingClientRect().height))].join(' ')"; }
hover_rows() {
  local sel g base=""
  # The first move after a key only records where the pointer rests.
  scripts/ui hover "${@: -1}"
  for sel in "$@"; do
    if ! scripts/ui hover "$sel"; then
      echo "chat-model: $sel slid out from under the pointer: the menu's top and height read '$(geometry)', not '$base'" >&2
      exit 1
    fi
    scripts/ui until "!!document.querySelector($(_cs_js "$sel[data-active]"))" --timeout 5
    g="$(geometry)"
    base="${base:-$g}"
    if [[ "$g" != "$base" ]]; then
      echo "chat-model: with $sel highlighted the menu's top and height read '$g', not '$base'" >&2
      exit 1
    fi
    if [[ "$(row_heights)" == *' '* ]]; then
      echo "chat-model: with $sel highlighted the rows' heights differ: $(row_heights)" >&2
      exit 1
    fi
  done
}
row_sels() { q "[...document.querySelectorAll('$menu [data-model-row]')].map((e) => '[data-model-row=\"' + e.dataset.modelRow + '\"]').join(' ')"; }
# shellcheck disable=SC2046
hover_rows $(row_sels) '[data-model-more]'
CS_NAME=model _cs_model_to more
scripts/ui key Enter
scripts/ui wait '[data-model-row="claude-haiku-4-5-20251001"][data-active]' --timeout 5
# shellcheck disable=SC2046
hover_rows $(row_sels)
[[ "$(q "document.querySelector('$menu').innerText.includes('Haiku 4.5 has no effort setting')")" == true ]]
# Every row under a real pointer keeps its height, and no two highlighted or ticked rows touch.
scripts/ui check hover-stable --selector "$menu [data-model-row], $menu [data-model-more]"
scripts/ui key Escape
menu_gone
