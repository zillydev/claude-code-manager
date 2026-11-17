#!/usr/bin/env bash
# One session whose reply carries each shape Claude Code persists for reasoning: a summary tagged
# `narration` (2.1.263+), one tagged `thinking` (2.1.326+), and real thinking, stored empty.
set -euo pipefail
[[ $# -eq 1 ]] || { echo "usage: $0 CLAUDE_CONFIG_DIR" >&2; exit 1; }

python3 -I - "$1" <<'PY'
import json, os, re, sys, uuid
root = sys.argv[1]
cwd = "/tmp/narration-fixture"
proj = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
os.makedirs(proj, exist_ok=True)
NS = uuid.UUID("9b2e4c71-0d3a-4f58-8e6b-7c7c7c7c7c7c")
sid = str(uuid.uuid5(NS, "session"))
sig = {"narration": "CAQS3AsKEQgRGAI4AUIJbmFycmF0aW9uEgxeLYZBo19ITjALvVkaDGi9gbiBSXwmSG4ckSIw",
       "thinking": "CAQSgA8KEAgRGAI4AUIIdGhpbmtpbmcSDNqP4yjVRuVuvUJ/"}
lines, parent = [], None
def add(n, body):
    global parent
    u = str(uuid.uuid5(NS, f"line-{n}"))
    lines.append({"uuid": u, "parentUuid": parent, "sessionId": sid, "cwd": cwd, "isSidechain": False,
                  "timestamp": f"2026-11-01T09:00:{n:02d}.000Z", "version": "2.1.326"} | body)
    parent = u
asst = lambda content: {"type": "assistant", "message": {"role": "assistant", "model": "claude-opus-5-5",
                                                          "stop_reason": "end_turn", "content": content}}
think = lambda text, kind: {"type": "thinking", "thinking": text, "signature": sig[kind]}
add(0, {"type": "user", "message": {"role": "user", "content": "why does the build fail?"}})
add(1, asst([think("Tagged narration: the linker step looks wrong.", "narration")]))
add(2, asst([think("Tagged thinking: I'm switching to the repo now to create a branch. " + "The TODOS item "
                   "needs its text updated to record the research finding, but it stays unticked until the merge. " * 3
                   + "Last comes the zebrafish check.", "thinking")]))
add(3, asst([think("", "thinking")]))
add(4, asst([{"type": "text", "text": "The linker flags were stale."}]))
with open(os.path.join(proj, sid + ".jsonl"), "w") as f:
    f.writelines(json.dumps(l) + "\n" for l in lines)
print(sid)
PY
