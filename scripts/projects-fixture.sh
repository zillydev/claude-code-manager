#!/usr/bin/env bash
# Usage: scripts/projects-fixture.sh CLAUDE_CONFIG_DIR. One session per folder under CLAUDE_CONFIG_DIR/work:
# a/app and b/app share a name, solo is a one-folder project, and gone's folder is never created.
set -euo pipefail
[[ $# -ge 1 ]] || { echo "usage: $0 CLAUDE_CONFIG_DIR" >&2; exit 1; }

python3 -I - "$1" <<'PY'
import json, os, re, sys, uuid

root = os.path.abspath(sys.argv[1])
work = os.path.join(root, "work")
NS = uuid.UUID("0c6f1d2e-5b7a-4c1e-9d3f-a1b2c3d4e5f6")
for i, (rel, make) in enumerate([("a/app", True), ("b/app", True), ("solo", True), ("gone", False)]):
    cwd = os.path.join(work, rel)
    if make:
        os.makedirs(cwd, exist_ok=True)
    sid = str(uuid.uuid5(NS, "session-" + rel))
    proj = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
    os.makedirs(proj, exist_ok=True)
    u, a = str(uuid.uuid5(NS, rel + "-u")), str(uuid.uuid5(NS, rel + "-a"))
    ts = f"2026-11-01T09:0{i}:00Z"
    base = {"sessionId": sid, "cwd": cwd, "timestamp": ts, "isSidechain": False}
    lines = [
        {**base, "type": "user", "uuid": u, "parentUuid": None,
         "message": {"role": "user", "content": f"What lives in {rel}?"}},
        {**base, "type": "assistant", "uuid": a, "parentUuid": u,
         "message": {"id": "msg_" + rel.replace("/", "_"), "role": "assistant", "model": "claude-opus-4-8",
                     "stop_reason": "end_turn", "content": [{"type": "text", "text": f"The {rel} project."}]}},
    ]
    with open(os.path.join(proj, sid + ".jsonl"), "w") as f:
        f.writelines(json.dumps(l) + "\n" for l in lines)
PY
