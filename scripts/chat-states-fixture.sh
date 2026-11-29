#!/usr/bin/env bash
# One finished session per chat state reached on top of history (scripts/chat-states.sh), for the stand-in to continue:
# fixed ids, times and mtimes, cwd DIR/work. Prints "<state> <session id>" per line.
set -euo pipefail
[[ $# -eq 1 ]] || { echo "usage: $0 CLAUDE_CONFIG_DIR" >&2; exit 1; }

CLAUDE_CONFIG_DIR="$1" "$(dirname "$0")/fake-claude" --check-sandbox || exit 2
CS_TESTDATA="$(cd "$(dirname "$0")/../crates/app/src/chat/testdata" && pwd -P)" python3 -I - "$1" <<'PY'
import json, os, re, sys, uuid
from datetime import datetime, timedelta, timezone

root = os.path.abspath(sys.argv[1])
cwd = os.path.join(root, "work")
os.makedirs(cwd, exist_ok=True)
proj = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
os.makedirs(proj, exist_ok=True)
NS = uuid.UUID("5c1a7e0d-2b4f-4c8e-9a3d-7e7e7e7e7e7e")


def folder(state):
    """The session's cwd and its project folder: DIR/work, or DIR/work-<state> for one in OWN_FOLDER."""
    own = os.path.join(root, f"work-{state}") if state in OWN_FOLDER else cwd
    os.makedirs(own, exist_ok=True)
    p = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", own))
    os.makedirs(p, exist_ok=True)
    return own, p
BASE = datetime(2026, 11, 1, 9, 0, tzinfo=timezone.utc)
MODEL = "claude-opus-5-5"
STATES = [
    "history", "history-draft", "starting", "thinking", "text-mid-sentence", "question-several",
    "question-over-draft", "queued-one", "queued-three", "stopped-mid-text", "local-command", "refused-command",
    "failed-turn", "crashed", "crashed-queued", "failed-to-start", "hosted-terminal", "hosted-other-window", "terminal-of-chat",
    "file-gone", "reloaded-mid-turn", "reloaded-question", "other-session-streaming", "switched-back-mid-turn",
    "no-break-string", "paste-300-lines", "ime-draft", "text-mid-code", "markdown", "input-bash", "input-edit",
    "input-write-300", "tool-running", "tools-three", "after-result", "subagent-running", "background-idle",
    "question-one", "question-parts", "question-multi", "question-long-700", "permission-bash", "permission-edit",
    "question-then-permission", "stopped-mid-tool", "retrying", "compacting", "usage-warning", "closing",
    "reply-input-edit", "reply-table", "reply-settled", "stopped-thinking", "permission-guarded", "permission-strict",
    "question-preview", "queued-reloaded", "queued-reloaded-moving", "stopped-with-queued", "queue-taken-back",
    "background-followup", "question-over-queue", "retrying-countdown", "turn-done",
    "failed-server", "failed-limit", "failed-limit-reset", "failed-auth", "failed-api-key", "failed-too-long",
    "failed-refusal", "killed", "failed-queued", "folder-gone",
    "slash-menu", "slash-menu-filtered", "slash-ghost", "slash-menu-running", "slash-refused", "slash-unknown",
    "model-menu", "model-menu-session", "model-menu-max", "model-menu-more", "model-menu-running", "model-menu-question",
    "model-effortless", "model-save-failed",
]
# Sessions in a folder of their own, which a proof may move away.
OWN_FOLDER = {"folder-gone"}


def write(state, n):
    sid = str(uuid.uuid5(NS, state))
    cwd, proj = folder(state)
    clock = [BASE + timedelta(minutes=10 * n)]
    lines = []

    def line(kind, body):
        clock[0] += timedelta(seconds=5)
        key = f"{state}-{len(lines)}"
        l = {"parentUuid": lines[-1]["uuid"] if lines else None, "isSidechain": False, "userType": "external",
             "cwd": cwd, "sessionId": sid, "version": "2.1.330", "type": kind, **body,
             "uuid": str(uuid.uuid5(NS, key)), "timestamp": clock[0].isoformat(timespec="milliseconds").replace("+00:00", "Z")}
        lines.append(l)
        return l

    def prompt(text):
        line("user", {"message": {"role": "user", "content": text}})

    def say(block, stop="end_turn", mid=None):
        key = mid or f"{state}-{len(lines)}"
        line("assistant", {"requestId": f"req_{key}", "message": {
            "model": MODEL, "id": f"msg_{key}", "type": "message", "role": "assistant", "content": [block],
            "stop_reason": stop, "stop_sequence": None}})

    prompt(f"{state}: what does this repo do?")
    say({"type": "thinking", "thinking": "Look at the README first.", "signature": "sig"}, mid=f"{state}-a")
    say({"type": "text", "text": "It browses and drives **Claude Code** sessions:\n\n- a sidebar of sessions\n"
                                 "- a transcript per session\n- a composer to continue one"}, mid=f"{state}-a")
    if state == "history":
        prompt("which scripts drive the app?")
        tool = {"type": "tool_use", "id": "toolu_history_ls", "name": "Bash",
                "input": {"command": "ls scripts", "description": "List the scripts"}, "caller": {"type": "direct"}}
        say(tool, stop="tool_use", mid="history-b")
        out = "agent-app.sh\nfake-claude\nprove\nui"
        line("user", {"message": {"role": "user", "content": [{"type": "tool_result", "content": out,
                                                               "tool_use_id": "toolu_history_ls"}]},
                      "toolUseResult": {"stdout": out, "stderr": "", "interrupted": False, "isImage": False}})
        say({"type": "text", "text": "`scripts/agent-app.sh` starts the hidden copy and `scripts/ui` drives it."},
            mid="history-c")
    path = os.path.join(proj, sid + ".jsonl")
    with open(path, "w") as f:
        f.writelines(json.dumps(l) + "\n" for l in lines)
    os.utime(path, (clock[0].timestamp(), clock[0].timestamp()))
    print(state, sid)


for n, state in enumerate(STATES):
    write(state, n)

# Real session files under this sandbox's cwd: reopened-real, turn-reply.jsonl's own as the real claude wrote it, the
# newest; slash-tui, the lane TUI's command lines, the oldest, so no other state's place in the sidebar moves.
for state, name, minutes in (("reopened-real", "turn-reply.jsonl", 10 * len(STATES)),
                             ("slash-tui", "sessions/slash-tui.jsonl", -10)):
    recording = os.path.join(os.environ["CS_TESTDATA"], name)
    sid = str(uuid.uuid5(NS, state))
    main = None
    lines = []
    # A checkout from before the recording (a base walk's) has no such session.
    for raw in open(recording) if os.path.exists(recording) else []:
        entry = json.loads(raw)
        if "file" not in entry or "/" in entry.get("path", ""):
            continue
        main = main or entry["path"]
        if entry["path"] != main:
            continue
        line = json.loads(entry["file"])
        if "sessionId" in line:
            line["sessionId"] = sid
        if "cwd" in line:
            line["cwd"] = cwd
        lines.append(json.dumps(line) + "\n")
    if lines:
        path = os.path.join(proj, sid + ".jsonl")
        with open(path, "w") as f:
            f.writelines(lines)
        at = (BASE + timedelta(minutes=minutes)).timestamp()
        os.utime(path, (at, at))
        print(state, sid)
PY
