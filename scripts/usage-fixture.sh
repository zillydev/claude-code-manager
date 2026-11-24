#!/usr/bin/env bash
# One session whose first reply is one API message written as three lines, each repeating the
# message's usage as Claude Code does, and whose second reply is one line.
set -euo pipefail
[[ $# -eq 1 ]] || { echo "usage: $0 CLAUDE_CONFIG_DIR" >&2; exit 1; }

python3 -I - "$1" <<'PY'
import json, os, re, sys, uuid
root = sys.argv[1]
cwd = "/tmp/usage-fixture"
proj = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
os.makedirs(proj, exist_ok=True)
NS = uuid.UUID("5d1f0a3c-77b2-4e19-9c4d-abcde0000000")
sid = str(uuid.uuid5(NS, "session"))
lines, parent = [], None
def add(n, body):
    global parent
    u = str(uuid.uuid5(NS, f"line-{n}"))
    lines.append({"uuid": u, "parentUuid": parent, "sessionId": sid, "cwd": cwd, "isSidechain": False,
                  "timestamp": f"2026-11-01T09:00:{n:02d}.000Z", "version": "2.1.326"} | body)
    parent = u
def asst(msg, out, content, stop="tool_use"):
    usage = {"input_tokens": 12, "output_tokens": out, "cache_creation_input_tokens": 300, "cache_read_input_tokens": 4000}
    return {"type": "assistant", "message": {"id": msg, "role": "assistant", "model": "claude-opus-5-5",
                                             "stop_reason": stop, "content": content, "usage": usage}}
add(0, {"type": "user", "message": {"role": "user", "content": "how many tokens did that take?"}})
add(1, asst("msg_one", 2500, [{"type": "text", "text": "Counting the lines first."}]))
add(2, asst("msg_one", 2500, [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "wc -l notes.md"}}]))
add(3, asst("msg_one", 2500, [{"type": "tool_use", "id": "t2", "name": "Bash", "input": {"command": "wc -w notes.md"}}]))
add(4, {"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "12 notes.md"}]}})
add(5, {"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t2", "content": "80 notes.md"}]}})
add(6, asst("msg_two", 1500, [{"type": "text", "text": "Twelve lines, eighty words."}], "end_turn"))
with open(os.path.join(proj, sid + ".jsonl"), "w") as f:
    f.writelines(json.dumps(l) + "\n" for l in lines)
print(sid)
PY
