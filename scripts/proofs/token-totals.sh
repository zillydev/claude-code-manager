#!/usr/bin/env bash
# Proof: the transcript's token totals count a reply once however many lines Claude Code wrote it as, on open and as lines arrive.
# fixture: scripts/usage-fixture.sh
set -euo pipefail

sid=$(python3 -I -c 'import uuid; print(uuid.uuid5(uuid.UUID("5d1f0a3c-77b2-4e19-9c4d-abcde0000000"), "session"))')
totals() { scripts/ui js "[...document.querySelectorAll('span')].find(s => s.children.length === 0 && s.textContent.includes(' cache-r'))?.textContent.trim() ?? ''"; }

scripts/ui focus
scripts/ui click "[data-session-id=\"$sid\"]"
scripts/ui wait 'text=Twelve lines, eighty words.' --timeout 10
scripts/ui click '[data-details-toggle]'
scripts/ui wait '[data-details-popover]' --timeout 5
# Two API messages, the first written as three lines that each repeat its usage.
[[ "$(totals)" == "24 in · 4k out · 600 cache-w · 8k cache-r" ]]

# A further line of the second message adds nothing; a third message adds its own.
python3 -I - "$PROOF_SANDBOX" "$sid" <<'PY'
import glob, json, os, sys, uuid
root, sid = sys.argv[1], sys.argv[2]
path = glob.glob(os.path.join(root, "projects", "*", sid + ".jsonl"))[0]
last = json.loads(open(path).read().splitlines()[-1])
def line(n, parent, msg, out, text):
    usage = {"input_tokens": 12, "output_tokens": out, "cache_creation_input_tokens": 300, "cache_read_input_tokens": 4000}
    return {"type": "assistant", "uuid": str(uuid.uuid5(uuid.UUID(sid), f"more-{n}")), "parentUuid": parent, "sessionId": sid,
            "cwd": last["cwd"], "isSidechain": False, "timestamp": f"2026-11-01T09:01:{n:02d}.000Z", "version": "2.1.326",
            "message": {"id": msg, "role": "assistant", "model": "claude-opus-5-5", "stop_reason": "end_turn",
                        "content": [{"type": "text", "text": text}], "usage": usage}}
first = line(1, last["uuid"], "msg_two", 1500, "The same message, one line more.")
second = line(2, first["uuid"], "msg_three", 1000, "A third message.")
with open(path, "a") as f:
    f.write(json.dumps(first) + "\n" + json.dumps(second) + "\n")
PY
scripts/ui wait 'text=A third message.' --timeout 10
scripts/ui until "[...document.querySelectorAll('span')].some(s => s.textContent.trim() === '36 in · 5k out · 900 cache-w · 12k cache-r')" --timeout 5
