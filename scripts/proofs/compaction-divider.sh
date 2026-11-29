#!/usr/bin/env bash
# Proof: only a compaction draws the "Conversation compacted" divider; a prompt re-sent after an unanswered interrupt (a new root) draws none, opened or tailed.
# fixture: scripts/compaction-fixture.sh
set -euo pipefail

sid() { python3 -I -c "import uuid; print(uuid.uuid5(uuid.UUID('5d1c0a3e-7b42-4e6f-9a18-c0c0c0c0c0c0'), '$1'))"; }
dividers='[...document.querySelectorAll("span")].filter(s => /Conversation compacted/.test(s.textContent)).map(s => s.textContent.trim())'
scripts/ui focus

scripts/ui click "[data-session-id=\"$(sid compacted)\"]"
scripts/ui wait 'text=Migration finished.' --timeout 10
[[ "$(scripts/ui js "JSON.stringify($dividers)")" == '["Conversation compacted · 2 messages above"]' ]]

interrupted=$(sid interrupted)
scripts/ui click "[data-session-id=\"$interrupted\"]"
scripts/ui wait 'text=Use the spikes root.' --timeout 10
[[ "$(scripts/ui js "JSON.stringify($dividers)")" == '[]' ]]

# The same shape arriving while the session is open: Esc before a reply, then the prompt again.
python3 -I - "$PROOF_SANDBOX/projects/-tmp-compaction-fixture/$interrupted.jsonl" "$interrupted" <<'PY'
import json, sys, uuid
path, sid = sys.argv[1:]
base = {"sessionId": sid, "cwd": "/tmp/compaction-fixture", "isSidechain": False, "version": "2.1.326"}
a, b, c = (str(uuid.uuid4()) for _ in range(3))
lines = [
    base | {"uuid": a, "parentUuid": None, "timestamp": "2026-11-01T09:01:00.000Z", "type": "user",
            "message": {"role": "user", "content": "and for audio"}},
    base | {"uuid": b, "parentUuid": None, "timestamp": "2026-11-01T09:01:05.000Z", "type": "user",
            "message": {"role": "user", "content": "and which one for audio analysis"}},
    base | {"uuid": c, "parentUuid": b, "timestamp": "2026-11-01T09:01:06.000Z", "type": "assistant",
            "message": {"role": "assistant", "model": "claude-opus-5-5", "stop_reason": "end_turn",
                        "content": [{"type": "text", "text": "The same spikes root."}]}},
]
with open(path, "a") as f:
    f.writelines(json.dumps(l) + "\n" for l in lines)
PY
scripts/ui wait 'text=The same spikes root.' --timeout 10
[[ "$(scripts/ui js "JSON.stringify($dividers)")" == '[]' ]]
