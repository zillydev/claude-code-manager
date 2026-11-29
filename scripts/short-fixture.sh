#!/usr/bin/env bash
# Writes two sessions that fit any window into a Claude config dir, for testing jumps that scroll nowhere.
# Usage: scripts/short-fixture.sh CLAUDE_CONFIG_DIR   (ids: uuid5 of NS below and "session-<key>", "<key>-<line>")
#   short    a question and its answer
#   rewound  a question, an answer, and a follow-up the session rewound away from before asking the kept one
set -euo pipefail
[[ $# -eq 1 ]] || { echo "usage: $0 CLAUDE_CONFIG_DIR" >&2; exit 1; }

python3 -I - "$1" <<'PY'
import json, os, re, sys, uuid
root = sys.argv[1]
cwd = "/tmp/short-fixture"
proj = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
os.makedirs(proj, exist_ok=True)
NS = uuid.UUID("6f6b5e2a-8a51-4a4e-9a7e-0f0f0f0f0f0f")
uid = lambda key: str(uuid.uuid5(NS, key))

def session(key, minute, turns):
    """turns: (line key, parent line key or None, kind, text), in file order."""
    sid = uid("session-" + key)
    lines = []
    for n, (k, parent, kind, text) in enumerate(turns):
        line = {"type": kind, "uuid": uid(f"{key}-{k}"), "parentUuid": parent and uid(f"{key}-{parent}"),
                "sessionId": sid, "cwd": cwd, "isSidechain": False,
                "timestamp": f"2026-11-02T09:{minute:02d}:{n * 10:02d}Z"}
        if kind == "user":
            line["message"] = {"role": "user", "content": text}
        else:
            line["message"] = {"id": f"msg_{key}_{k}", "role": "assistant", "model": "claude-opus-4-8",
                               "stop_reason": "end_turn", "content": [{"type": "text", "text": text}]}
        lines.append(line)
    with open(os.path.join(proj, sid + ".jsonl"), "w") as f:
        f.writelines(json.dumps(l) + "\n" for l in lines)

session("short", 0, [("u", None, "user", "A short question"),
                     ("a", "u", "assistant", "A short answer.")])
# The file ends on the kept follow-up, so the abandoned one is off the session's path.
session("rewound", 1, [("u0", None, "user", "A rewound question"),
                       ("a0", "u0", "assistant", "A first reply."),
                       ("u1", "a0", "user", "An abandoned quagga follow-up"),
                       ("a1", "u1", "assistant", "An abandoned reply."),
                       ("u2", "a0", "user", "A kept follow-up"),
                       ("a2", "u2", "assistant", "A kept reply.")])
PY
