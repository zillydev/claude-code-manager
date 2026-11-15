#!/usr/bin/env bash
# Writes a family of forked sessions into a Claude config dir, for testing fork displays.
# Usage: scripts/fork-fixture.sh CLAUDE_CONFIG_DIR [CWD]   (prints the five session ids)
#   A  parent, ~40 messages, one assistant message that is only a tool call
#   B  fork of A, one stamp on its cut line (as the app forks), plus messages of its own
#   C  fork of B at one of B's own messages, so it carries two stamps
#   D  fork of A with a stamp on every copied line and new ids (as Claude Code's own fork does)
#   E  fork of A at the tool-only message, with no prompt of its own
set -euo pipefail
[[ $# -ge 1 ]] || { echo "usage: $0 CLAUDE_CONFIG_DIR [CWD]" >&2; exit 1; }

python3 -I - "$1" "${2:-/tmp/fork-fixture}" <<'PY'
import json, os, re, sys, uuid
from datetime import datetime, timedelta, timezone

root, cwd = sys.argv[1], sys.argv[2]
proj = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
os.makedirs(proj, exist_ok=True)
NS = uuid.UUID("6f6b5e2a-8a51-4a4e-9a7e-0f0f0f0f0f0f")
sid = {k: str(uuid.uuid5(NS, "session-" + k)) for k in "ABCDE"}
clock = [datetime(2026, 11, 1, 9, 0, tzinfo=timezone.utc)]

def ts():
    clock[0] += timedelta(seconds=30)
    return clock[0].isoformat().replace("+00:00", "Z")

def line(kind, key, parent, content, session):
    u = str(uuid.uuid5(NS, key))
    base = {"type": kind, "uuid": u, "parentUuid": parent, "sessionId": session, "cwd": cwd,
            "timestamp": ts(), "isSidechain": False}
    if kind == "user":
        base["message"] = {"role": "user", "content": content}
    else:
        base["message"] = {"id": "msg_" + key, "role": "assistant", "model": "claude-opus-4-8",
                           "stop_reason": "end_turn", "content": content}
    return base

def text(t):
    return [{"type": "text", "text": t}]

a, parent = [], None
for i in range(20):
    u = line("user", f"A-u{i}", parent, f"Question {i}: how does step {i} of the build work?", sid["A"])
    a.append(u)
    if i == 10:  # a turn of only a tool call: Conversation mode hides it
        call = line("assistant", "A-tool", u["uuid"], [{"type": "tool_use", "id": "toolu_fixture", "name": "Bash", "input": {"command": "ls"}}], sid["A"])
        call["message"]["stop_reason"] = "tool_use"
        res = line("user", "A-toolres", call["uuid"], [{"type": "tool_result", "tool_use_id": "toolu_fixture", "content": "src\nCargo.toml"}], sid["A"])
        a += [call, res]
        parent = res["uuid"]
        continue
    r = line("assistant", f"A-a{i}", u["uuid"], text(f"Answer {i}. Step {i} reads its inputs, then writes step {i+1}'s.\n\n" + "More detail. " * 12), sid["A"])
    a.append(r)
    parent = r["uuid"]

def by_key(lines, key):
    want = str(uuid.uuid5(NS, key))
    return next(i for i, l in enumerate(lines) if l["uuid"] == want)

def app_fork(src, src_id, cut_key, new_id):
    """The app's fork: copy through the cut, rewrite sessionId, stamp only the cut line."""
    out = [dict(l, sessionId=new_id) for l in src[: by_key(src, cut_key) + 1]]
    out[-1]["forkedFrom"] = {"sessionId": src_id, "messageUuid": out[-1]["uuid"]}
    return out

b = app_fork(a, sid["A"], "A-a5", sid["B"])
p = b[-1]["uuid"]
for k, kind, content in [("B-u0", "user", "B: why does the parser hang on empty input?"),
                         ("B-a0", "assistant", text("It loops waiting for a token that never comes.")),
                         ("B-u1", "user", "B: and how would you fix it?"),
                         ("B-a1", "assistant", text("Return early when the input is empty."))]:
    l = line(kind, k, p, content, sid["B"]); b.append(l); p = l["uuid"]

c = app_fork(b, sid["B"], "B-a0", sid["C"])
l = line("user", "C-u0", c[-1]["uuid"], "C: try a streaming parser instead", sid["C"]); c.append(l)
c.append(line("assistant", "C-a0", l["uuid"], text("A streaming parser would avoid the wait."), sid["C"]))

d, remap = [], {}
for l in a[: by_key(a, "A-a14") + 1]:
    n = dict(l, sessionId=sid["D"], uuid=str(uuid.uuid5(NS, "D-" + l["uuid"])))
    n["parentUuid"] = remap.get(l["parentUuid"])
    n["forkedFrom"] = {"sessionId": sid["A"], "messageUuid": l["uuid"]}
    remap[l["uuid"]] = n["uuid"]; d.append(n)
l = line("user", "D-u0", d[-1]["uuid"], "D: what about caching the build outputs?", sid["D"]); d.append(l)
d.append(line("assistant", "D-a0", l["uuid"], text("Caching would skip unchanged steps."), sid["D"]))

e = app_fork(a, sid["A"], "A-toolres", sid["E"])

for k, lines in zip("ABCDE", (a, b, c, d, e)):
    with open(os.path.join(proj, sid[k] + ".jsonl"), "w") as f:
        f.writelines(json.dumps(x) + "\n" for x in lines)
    print(f"{k} {sid[k]}")
PY
