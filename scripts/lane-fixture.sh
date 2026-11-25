#!/usr/bin/env bash
# Writes a session for the real-claude lane: its cwd is under this checkout's copy state dir, the only place the lane
# runs sessions (tools run there without asking). Usage: scripts/lane-fixture.sh [CLAUDE_CONFIG_DIR]; prints id and cwd.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
dir="${1:-$("$ROOT/scripts/real-claude.sh" path)}"
state="$("$ROOT/scripts/agent-app.sh" paths | sed -n 's/^state=//p')"
cwd="$state/lane/scratch"
mkdir -p "$cwd"
cwd="$(cd "$cwd" && pwd -P)"

python3 -I - "$dir" "$cwd" <<'PY'
import json, os, re, sys, uuid
from datetime import datetime, timezone

root, cwd = sys.argv[1], sys.argv[2]
sid = str(uuid.uuid5(uuid.UUID("2d7c0a51-0b8e-4d4b-9f3c-5a5a5a5a5a5a"), "lane-" + cwd))
proj = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
os.makedirs(proj, exist_ok=True)
now = datetime.now(timezone.utc).isoformat().replace("+00:00", "Z")
u1, a1 = str(uuid.uuid4()), str(uuid.uuid4())
common = {"sessionId": sid, "cwd": cwd, "timestamp": now, "isSidechain": False, "userType": "external", "version": "2.1.332"}
lines = [
    {**common, "type": "user", "uuid": u1, "parentUuid": None, "message": {"role": "user", "content": "Reply with just the word ready."}},
    {**common, "type": "assistant", "uuid": a1, "parentUuid": u1, "message": {
        "id": "msg_lane", "type": "message", "role": "assistant", "model": "claude-haiku-5-5",
        "content": [{"type": "text", "text": "ready"}], "stop_reason": "end_turn",
        "usage": {"input_tokens": 1, "output_tokens": 1}}},
]
with open(os.path.join(proj, sid + ".jsonl"), "w", encoding="utf-8") as f:
    for line in lines:
        f.write(json.dumps(line) + "\n")
print(sid, cwd)
PY
