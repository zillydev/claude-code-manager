#!/usr/bin/env bash
# One session that launches subagents in the background, in the foreground and with a failed launch; two of them
# have written transcripts recording the effort they ran at, and the harness agent has yet to.
set -euo pipefail
[[ $# -eq 1 ]] || { echo "usage: $0 CLAUDE_CONFIG_DIR" >&2; exit 1; }

python3 -I - "$1" <<'PY'
import json, os, re, sys, uuid
root = sys.argv[1]
cwd = "/tmp/agent-fixture"
proj = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
os.makedirs(proj, exist_ok=True)
NS = uuid.UUID("8d2c4b6a-1e3f-4a5b-9c7d-2a2a2a2a2a2a")
sid = str(uuid.uuid5(NS, "session"))
lines, parent, n = [], None, 0
def add(body):
    global parent, n
    u = str(uuid.uuid5(NS, f"line-{n}"))
    lines.append({"uuid": u, "parentUuid": parent, "sessionId": sid, "cwd": cwd, "isSidechain": False,
                  "timestamp": f"2026-11-01T09:{n // 60:02d}:{n % 60:02d}.000Z", "version": "2.1.330"} | body)
    parent, n = u, n + 1
def say(text, stop="end_turn"):
    add({"type": "assistant", "message": {"role": "assistant", "model": "claude-opus-5-5", "stop_reason": stop,
                                          "content": [{"type": "text", "text": text}]}})
def agent(tid, inp, result, error=False):
    add({"type": "assistant", "message": {"role": "assistant", "model": "claude-opus-5-5", "stop_reason": "tool_use",
         "content": [{"type": "tool_use", "id": tid, "name": "Agent", "input": inp}]}})
    add({"type": "user", "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": tid, "content": [{"type": "text", "text": result}], "is_error": error}]}})
def launched(aid):
    return ("Async agent launched successfully. (This tool result is internal metadata — never quote or paste any part "
            f"of it, including the agentId below, into a user-facing reply.)\nagentId: {aid} (internal ID - do not mention "
            f"to user. Use SendMessage with to: '{aid}', summary: '<5-10 word recap>' to continue this agent.)\n"
            "The agent is working in the background. You will be notified automatically when it completes.\n"
            f"output_file: /private/tmp/claude-501/tasks/{aid}.output")

add({"type": "user", "message": {"role": "user", "content": "build the chat pane"}})
say("Launching the build agents now.", "tool_use")
agent("t1", {"description": "Build chat protocol translator", "subagent_type": "general-purpose", "model": "opus",
             "prompt": "You are building one package of a feature in the worktree `worktrees/chat-pane`.\n\n"
                       "**Read first:** `docs/specs/chat-pane-design.md` (the whole design; your part is \"Backend → protocol\").\n\n"
                       "**Your package:** you own exactly `chat/protocol.rs`. Implement every function:\n"
                       "- the `Translator`\n- the line builders\n\nReport the pub helpers you add & why."},
      launched("ad468b47ac7267773"))
agent("t2", {"description": "Build fake claude harness", "subagent_type": "general-purpose", "model": "sonnet",
             "isolation": "worktree", "run_in_background": True,
             "prompt": "Write a fake `claude` binary that replays recordings.\n\n## Steps\n1. Read the recordings\n2. Replay them"},
      launched("b9f0c1d2e3a4b5c6d"))
agent("t3", {"description": "Check spec coverage", "subagent_type": "Explore",
             "prompt": "List the spec sections that have no code yet."},
      "## Coverage\n\nTwo sections have **no code** yet:\n\n- Status table\n- Interrupts\n\nEverything else is built.")
agent("t4", {"description": "Review the diff", "subagent_type": "reviewer", "prompt": "Review `git diff main`."},
      "Agent type 'reviewer' not found. Available agents: general-purpose, Explore", error=True)
say("All four are accounted for.")
sub = os.path.join(proj, sid, "subagents")
os.makedirs(sub, exist_ok=True)
for aid, tid, effort in (("ad468b47ac7267773", "t1", "medium"), ("a5e6f7a8b9c0d1e2f", "t3", "low")):
    with open(os.path.join(sub, f"agent-{aid}.meta.json"), "w") as f:
        json.dump({"agentType": "general-purpose", "toolUseId": tid}, f)
    with open(os.path.join(sub, f"agent-{aid}.jsonl"), "w") as f:
        f.write(json.dumps({"type": "user", "isSidechain": True, "message": {"role": "user", "content": "go"}}) + "\n")
        f.write(json.dumps({"type": "assistant", "isSidechain": True, "effort": effort, "message": {"role": "assistant", "content": []}}) + "\n")
with open(os.path.join(sub, "agent-b9f0c1d2e3a4b5c6d.meta.json"), "w") as f:
    json.dump({"agentType": "general-purpose", "toolUseId": "t2"}, f)
with open(os.path.join(proj, sid + ".jsonl"), "w") as f:
    f.writelines(json.dumps(l) + "\n" for l in lines)
print(sid)
PY
