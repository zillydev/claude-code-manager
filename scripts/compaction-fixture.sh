#!/usr/bin/env bash
# Two sessions whose files each hold two conversation trees: `interrupted`, a prompt cut off by Esc before
# any reply and sent again (a new root), and `compacted`, an auto-compaction (a `compact_boundary` root).
set -euo pipefail
[[ $# -eq 1 ]] || { echo "usage: $0 CLAUDE_CONFIG_DIR" >&2; exit 1; }

python3 -I - "$1" <<'PY'
import json, os, re, sys, uuid
root = sys.argv[1]
cwd = "/tmp/compaction-fixture"
proj = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
os.makedirs(proj, exist_ok=True)
NS = uuid.UUID("5d1c0a3e-7b42-4e6f-9a18-c0c0c0c0c0c0")

def session(name, steps):
    sid = str(uuid.uuid5(NS, name))
    lines, parent = [], None
    for n, (new_root, body) in enumerate(steps):
        u = str(uuid.uuid5(NS, f"{name}-{n}"))
        lines.append({"uuid": u, "parentUuid": None if new_root else parent, "sessionId": sid, "cwd": cwd,
                      "isSidechain": False, "timestamp": f"2026-11-01T09:00:{n:02d}.000Z", "version": "2.1.326"} | body)
        parent = u
    with open(os.path.join(proj, sid + ".jsonl"), "w") as f:
        f.writelines(json.dumps(l) + "\n" for l in lines)

user = lambda text, **kw: {"type": "user", "message": {"role": "user", "content": text}} | kw
asst = lambda text: {"type": "assistant", "message": {"role": "assistant", "model": "claude-opus-5-5",
                                                       "stop_reason": "end_turn",
                                                       "content": [{"type": "text", "text": text}]}}
session("interrupted", [
    (True, user("which directory for video analysis")),
    (True, user("which directory is best for video analysis")),
    (False, asst("Use the spikes root.")),
])
session("compacted", [
    (True, user("start the migration")),
    (False, asst("Migration started.")),
    (True, {"type": "system", "subtype": "compact_boundary", "content": "Conversation compacted",
            "logicalParentUuid": str(uuid.uuid5(NS, "compacted-1")),
            "compactMetadata": {"trigger": "auto", "preTokens": 956000}}),
    (False, user("This session is being continued from a previous conversation.", isCompactSummary=True)),
    (False, user("finish the migration")),
    (False, asst("Migration finished.")),
])
PY
