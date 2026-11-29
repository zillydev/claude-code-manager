#!/usr/bin/env bash
# One finished session from 2026-11-01 for the chat proof to continue through scripts/fake-claude. Its cwd is a
# real directory beside the config dir, since the chat host starts claude there. Prints the session id.
set -euo pipefail
[[ $# -eq 1 ]] || { echo "usage: $0 CLAUDE_CONFIG_DIR" >&2; exit 1; }

python3 -I - "$1" <<'PY'
import json, os, re, sys, uuid
root = os.path.abspath(sys.argv[1])
cwd = os.path.join(os.path.dirname(root), "chat-work")
os.makedirs(cwd, exist_ok=True)
proj = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
os.makedirs(proj, exist_ok=True)
NS = uuid.UUID("7d2e4b91-3c5a-4f08-8e6d-1b1b1b1b1b1b")
sid = str(uuid.uuid5(NS, "session"))
base = lambda n, parent, at: {"parentUuid": parent, "isSidechain": False, "userType": "external", "cwd": cwd,
                              "sessionId": sid, "version": "2.1.330", "uuid": str(uuid.uuid5(NS, f"line-{n}")),
                              "timestamp": f"2026-11-01T09:00:{at:02d}.000Z"}
prompt = base(0, None, 0) | {"type": "user", "message": {"role": "user", "content": "what does this repo do?"}}
reply = base(1, prompt["uuid"], 5) | {"type": "assistant", "requestId": "req_chatfixture", "message": {
    "model": "claude-opus-5-5", "id": "msg_chatfixture", "type": "message", "role": "assistant",
    "stop_reason": "end_turn", "stop_sequence": None,
    "content": [{"type": "text", "text": "It browses and drives Claude Code sessions."}]}}
with open(os.path.join(proj, sid + ".jsonl"), "w") as f:
    f.writelines(json.dumps(l) + "\n" for l in (prompt, reply))
print(sid)
PY
