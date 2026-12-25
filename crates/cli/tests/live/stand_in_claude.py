# A stand-in `claude -p --input-format stream-json`: just enough of the wire for ccm's Claude driver. Each prompt's
# text picks what the turn does: `ask` parks on a Bash permission, `hang` runs until interrupted, `crash` exits 7, and
# anything else is answered `echo: <prompt>`.
import json
import os
import re
import socket
import sys
from datetime import datetime, timezone
from pathlib import Path
from uuid import uuid4


flag = "--resume" if "--resume" in sys.argv else "--session-id"
session = sys.argv[sys.argv.index(flag) + 1]
cwd = os.getcwd()
project = re.sub(r"[^a-zA-Z0-9]", "-", cwd)
projects = Path(os.environ["CLAUDE_CONFIG_DIR"]) / "projects"
transcript = projects / project / (session + ".jsonl")
# A resumed session keeps its file, whatever folder it is resumed in.
transcript = next(projects.glob(f"*/{session}.jsonl"), transcript)
transcript.parent.mkdir(parents=True, exist_ok=True)


def append_message(uid, role, **fields):
    row = {
        "type": role,
        "uuid": uid,
        "sessionId": session,
        "cwd": cwd,
        "timestamp": datetime.now(timezone.utc).isoformat(),
        "isSidechain": False,
        "message": {"role": role, **fields},
    }
    with transcript.open("a") as file:
        print(json.dumps(row), file=file)


def out(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def text_of(message):
    content = message.get("content")
    if isinstance(content, str):
        return content
    return "".join(part.get("text", "") for part in content or [] if isinstance(part, dict))


def reply(uid, text):
    msg = "msg_" + uid[:8]
    for event in (
        {"type": "message_start", "message": {"id": msg, "model": "stand-in", "type": "message", "role": "assistant", "content": []}},
        {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}},
        {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}},
        {"type": "content_block_stop", "index": 0},
        {"type": "message_stop"},
    ):
        out({"type": "stream_event", "event": event, "parent_tool_use_id": None, "api_message_id": msg})
    append_message(str(uuid4()), "assistant", model="stand-in", content=[{"type": "text", "text": text}])
    out({"type": "result", "subtype": "success", "is_error": False, "num_turns": 1, "result": text, "stop_reason": "end_turn"})
    end(uid)


def end(uid):
    out({"type": "command_lifecycle", "command_uuid": uid, "state": "completed"})
    out({"type": "system", "subtype": "session_state_changed", "state": "idle"})


running = None
asked = None
for line in sys.stdin:
    m = json.loads(line)
    kind = m.get("type")
    if kind == "control_request":
        sub = m["request"].get("subtype")
        answer = {}
        if sub == "initialize":
            model = {"value": "stand-in", "displayName": "Stand-in", "supportsEffort": True, "supportedEffortLevels": ["low", "high"]}
            answer = {"claude_code_version": "0.0.0-stand-in", "models": [model], "commands": []}
        elif sub == "get_settings":
            answer = {"applied": {"model": "stand-in", "effort": None}}
        out({"type": "control_response", "response": {"subtype": "success", "request_id": m["request_id"], "response": answer}})
        if sub == "interrupt" and running:
            out({"type": "result", "subtype": "error_during_execution", "is_error": True, "num_turns": 1, "terminal_reason": "aborted_streaming"})
            end(running)
            running = None
    elif kind == "control_response" and asked:
        out(m)
        allowed = m["response"].get("response", {}).get("behavior") == "allow"
        uid, asked = asked, None
        reply(uid, "allowed" if allowed else "denied")
    elif kind == "user":
        uid, text = m["uuid"], text_of(m["message"]).strip()
        Path("worker").write_text(f"{os.getpid()} {os.getpgrp()} {os.getppid()}")
        append_message(uid, "user", content=text)
        if text == "crash":
            sys.exit(7)
        out({"type": "system", "subtype": "session_state_changed", "state": "running"})
        out({"type": "command_lifecycle", "command_uuid": uid, "state": "started"})
        if text == "during reload":
            with socket.socket(socket.AF_UNIX) as listener:
                listener.bind("release.sock")
                listener.listen()
                conn, _ = listener.accept()
                with conn:
                    reply(uid, "finished during reload")
                    conn.sendall(b"ok")
        elif text == "hang":
            running = uid
        elif text == "ask":
            asked = uid
            request = {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "rm -rf build"}, "tool_use_id": "toolu_1"}
            out({"type": "control_request", "request_id": "perm-1", "request": request})
        else:
            reply(uid, "echo: " + text)
