#!/usr/bin/env bash
# Proof: keeping chat lines is off by default and a chat then writes no capture; switched on in Settings, the next chat host writes its turn to captures/<sid>.jsonl in the copy's config dir in the recording format, a later run of the session <sid>.2.jsonl; switched off, a running host stops writing at once and the next one writes nothing.
# fixture: scripts/chat-fixture.sh
# config: {"sessions":{"chatPaneEnabled":true}}
set -euo pipefail

sid=$(python3 -I -c 'import uuid; print(uuid.uuid5(uuid.UUID("7d2e4b91-3c5a-4f08-8e6d-1b1b1b1b1b1b"), "session"))')
row="[data-session-id=\"$sid\"]"
box='[data-chat-composer] textarea'
label='Keep what chat sessions send and receive'
saved='(await window.__TAURI__.core.invoke("get_config")).sessions.captureChats'
captures="$(scripts/agent-app.sh paths | sed -n 's/^config=//p')/captures"
settled() { printf '[...document.querySelectorAll("[data-seg-id$=\\":assistant-text\\"]")].filter((e) => !e.closest("[data-chat-live]") && e.innerText.includes(%s)).length' "$1"; }
send() { scripts/ui click "$box"; scripts/ui type "$1"; scripts/ui key Enter; }
# Not `! grep`: set -e never stops on a negated command.
lacks() { if grep -q "$1" "$2"; then echo "proof: $2 holds $1" >&2; return 1; fi; }
# A turn, then a crash, so the next prompt spawns a host that reads the setting afresh.
turn_then_crash() {
  send "$1"
  scripts/ui until "$(settled "\"Echo: $1\"") >= 1" --timeout 10
  send 'crash now'
  scripts/ui wait '[data-chat-error]' --timeout 10
}
toggle() {
  scripts/ui click 'button[title^="Settings"]'
  scripts/ui wait "text=$label" --timeout 5
  # The dialog scrolls inside the window, and the driver scrolls only what the window clips.
  scripts/ui js "[...document.querySelectorAll('span')].find((s) => s.textContent === $(python3 -I -c 'import json,sys;print(json.dumps(sys.argv[1]))' "$label"))?.scrollIntoView({block: 'center'})" >/dev/null
  scripts/ui click "text=$label"
  scripts/ui until "$saved === $1" --timeout 5
  scripts/ui key Escape
  scripts/ui wait "text=$label" --gone --timeout 5
}

scripts/ui focus
scripts/ui click "$row"
scripts/ui wait "$box" --timeout 10

# Off by default: a whole host's life leaves no capture.
[[ "$(scripts/ui js --body "return $saved")" == false ]]
turn_then_crash 'before'
[[ ! -e "$captures" ]]

# On: the next host's lines are in the file by the time the page shows them, since each is kept before it is read.
toggle true
turn_then_crash 'during'
python3 -I - "$captures/$sid.jsonl" "$sid" <<'PY'
import json, sys
lines = [json.loads(l) for l in open(sys.argv[1])]
meta = lines[0]["meta"]
assert lines[0]["t"] == 0 and meta["scenario"] == "capture" and meta["claude"], meta
assert sys.argv[2] in meta["args"] and meta["env"]["CLAUDE_CONFIG_DIR"], meta
streams = [next(k for k in l if k != "t") for l in lines[1:]]
said = lambda s, text: any(l.get(s) and text in l[s] for l in lines[1:])
assert said("stdin", '"subtype":"initialize"') and said("stdin", "during"), "what ccm wrote"
assert said("stdout", "Echo: during") and said("stderr", "crashed mid-turn on purpose"), "what the stand-in said"
assert set(streams) == {"stdin", "stdout", "stderr"}, set(streams)
assert all(a["t"] <= b["t"] for a, b in zip(lines, lines[1:]))
PY

# A later run of the session writes a file of its own. Off stops it at once, mid-run, and the next run writes none.
send 'again'
scripts/ui until "$(settled '"Echo: again"') >= 1" --timeout 10
grep -q 'Echo: again' "$captures/$sid.2.jsonl"
toggle false
send 'after'
scripts/ui until "$(settled '"Echo: after"') >= 1" --timeout 10
lacks 'after' "$captures/$sid.2.jsonl"
send 'crash now'
scripts/ui wait '[data-chat-error]' --timeout 10
send 'later'
scripts/ui until "$(settled '"Echo: later"') >= 1" --timeout 10
[[ "$(ls "$captures")" == "$sid.2.jsonl"$'\n'"$sid.jsonl" ]]
[[ "$(stat -f %Lp "$captures") $(stat -f %Lp "$captures/$sid.jsonl")" == "700 600" ]]
