#!/usr/bin/env bash
# One session that launches subagents and workflows, messages one, runs a skill, tracks and stops tasks, gets notices;
# two subagents have transcripts recording the effort they ran at, and the harness agent has yet to write one.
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
def tool(tid, name, inp, result):
    add({"type": "assistant", "message": {"role": "assistant", "model": "claude-opus-5-5", "stop_reason": "tool_use",
         "content": [{"type": "tool_use", "id": tid, "name": name, "input": inp}]}})
    add({"type": "user", "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": tid, "content": [{"type": "text", "text": result}]}]}})
def task(status, summary, result=None):
    body = f"<task-notification>\n<task-id>x</task-id>\n<status>{status}</status>\n<summary>{summary}</summary>\n"
    if result is not None:
        body += f"<result>{result}</result>\n"
    add({"type": "user", "message": {"role": "user", "content": body + "</task-notification>"}})

tool("t5", "SendMessage", {"to": "ad468b47ac7267773", "summary": "Protocol fixes from the review",
     "message": "Follow-up on your **Protocol** package:\n\n1. `Translator::feed` must never panic\n2. Keep the line builders pure"},
     json.dumps({"success": True, "message": "Resuming agent ad468b4", "resumedAgentId": "ad468b47ac7267773"}))
task("completed", 'Agent "Build chat protocol translator" finished',
     "The protocol package is built.\n\n**What I built**\n- `chat/protocol.rs` with the `Translator`\n- fixtures under `&lt;sandbox&gt;/chat-work`")
task("killed", 'Background command "cd chat &amp;&amp; cargo test" was stopped')
def launched_wf(run, summary):
    return (f"Workflow launched in background. Task ID: w{run[-6:]}\nSummary: {summary}\nTranscript dir: /tmp/x/workflows/{run}\n"
            f"Run ID: {run}\nTo resume after editing the script, with the same args if this run had any: …\n\n"
            "You will be notified when it completes. Use /workflows to watch live progress.")
review = ("export const meta = {\n  name: 'review-changes',\n  description: 'Review changed files across dimensions',\n"
          "  phases: [{ title: 'Review' }],\n}\nconst found = await agent('Review the diff for bugs', { label: 'review:bugs' })\n"
          "return { found }")
tool("t6", "Workflow", {"script": review}, launched_wf("wf_9c1d2e3f-4a5", "Review changed files across dimensions"))
# A notice that lands while the assistant is mid-turn is queued: Claude Code writes it as an attachment, not a user line.
add({"type": "attachment", "attachment": {"type": "queued_command", "origin": {"kind": "task-notification"}, "prompt":
     "<task-notification>\n<task-id>y</task-id>\n<status>completed</status>\n"
     "<summary>Agent \"Build fake claude harness\" finished</summary>\n"
     "<result>The harness replays **both** recordings.</result>\n</task-notification>"}})
tool("t7", "Workflow", {"scriptPath": "/tmp/skills/session-read/session-digest.js",
                        "args": {"plan": {"chunks": [{"i": 1, "of": 2, "tokens": 28591}]}}},
     launched_wf("wf_32b5841a-2b3", "Answer a question about a long session"))
task("completed", 'Dynamic workflow "review-changes" completed',
     json.dumps({"answer": "You reported **14 bugs**.\n\n## Chunk 1\n- YouTube capture worked"})[:-8]
     + "\n... (truncated 118018 chars, full result in /tmp/tasks/wsj6l0ewo.output)")
tool("t8", "Skill", {"skill": "kb", "args": "search for **DNS** activation"}, "Launching skill: kb")
tool("t14", "TaskList", {}, "No tasks found")
tool("t9", "TaskCreate", {"subject": "Port the protocol", "description": "Move `chat/protocol.rs` over and keep its **tests** green", "activeForm": "Porting"},
     "Task #1 created successfully: Port the protocol")
tool("t10", "TaskUpdate", {"taskId": "1", "status": "in_progress"}, "Updated task #1 status")
tool("t11", "TaskUpdate", {"taskId": "1", "addBlockedBy": ["2"], "description": "Waiting on the **fixtures**"},
     "Updated task #1 blockedBy, description")
tool("t12", "Bash", {"command": "tail -F chat.log", "description": "Watch the chat log", "run_in_background": True},
     "Command did not complete within its 120s timeout and was moved to the background (ID: b28f2owu2). "
     "Output is being written to: /tmp/tasks/b28f2owu2.output")
tool("t15", "TaskGet", {"taskId": "1"}, "Task #1: Port the protocol\nStatus: in_progress")
tool("t16", "TaskOutput", {"task_id": "b28f2owu2", "block": True, "timeout": 30000},
     "<retrieval_status>timeout</retrieval_status>\n\n<task_id>b28f2owu2</task_id>\n\n<task_type>local_bash</task_type>\n\n"
     "<status>running</status>\n\n<output>\nconnected\nwaiting for messages\n</output>")
tool("t13", "TaskStop", {"task_id": "b28f2owu2"},
     json.dumps({"message": "Successfully stopped task: b28f2owu2 (tail -F chat.log)", "task_id": "b28f2owu2"}))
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
