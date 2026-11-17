#!/usr/bin/env bash
# One session with an AskUserQuestion card answered each way Claude Code records it: a pick with a preview, several
# picks with a typed note, a dismissal, and one still waiting for an answer.
set -euo pipefail
[[ $# -eq 1 ]] || { echo "usage: $0 CLAUDE_CONFIG_DIR" >&2; exit 1; }

python3 -I - "$1" <<'PY'
import json, os, re, sys, uuid
root = sys.argv[1]
cwd = "/tmp/ask-fixture"
proj = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
os.makedirs(proj, exist_ok=True)
NS = uuid.UUID("3f1a9d20-6b7e-4c11-9a2d-5e5e5e5e5e5e")
sid = str(uuid.uuid5(NS, "session"))
lines, parent, n = [], None, 0
def add(body):
    global parent, n
    u = str(uuid.uuid5(NS, f"line-{n}"))
    lines.append({"uuid": u, "parentUuid": parent, "sessionId": sid, "cwd": cwd, "isSidechain": False,
                  "timestamp": f"2026-11-01T09:{n // 60:02d}:{n % 60:02d}.000Z", "version": "2.1.326"} | body)
    parent, n = u, n + 1
def say(text, stop="end_turn"):
    add({"type": "assistant", "message": {"role": "assistant", "model": "claude-opus-5-5", "stop_reason": stop,
                                          "content": [{"type": "text", "text": text}]}})
def ask(tid, questions, result, error=False):
    add({"type": "assistant", "message": {"role": "assistant", "model": "claude-opus-5-5", "stop_reason": "tool_use",
         "content": [{"type": "tool_use", "id": tid, "name": "AskUserQuestion", "input": {"questions": questions}}]}})
    if result is not None:
        add({"type": "user", "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tid, "content": result, "is_error": error}]}})

add({"type": "user", "message": {"role": "user", "content": "set up the release flow"}})
say("A couple of choices first.", "tool_use")
q1 = "Where should release notes live?"
ask("t1", [{"question": q1, "header": "Notes", "multiSelect": False, "options": [
    {"label": "CHANGELOG.md", "description": "One file at the root", "preview": "## Unreleased\n- Added: …"},
    {"label": "GitHub releases", "description": "Written per tag on the releases page, so each version's notes sit next to its download"}]}],
    f'Your questions have been answered: "{q1}"="CHANGELOG.md" selected preview:\n## Unreleased\n- Added: …. '
    'You can now continue with these answers in mind.')
q2, q3 = "Which platforms should CI build?", "Anything else for the release job?"
ask("t2", [
    {"question": q2, "header": "Platforms", "multiSelect": True, "options": [
        {"label": "macOS"}, {"label": "Linux"}, {"label": "Windows"}]},
    {"question": q3, "header": "Extras", "multiSelect": False, "options": [
        {"label": "Nothing"}, {"label": "Sign the binaries"}]}],
    f'Your questions have been answered: "{q2}"="macOS, Linux", "{q3}"=(no option selected) notes: '
    'attach the dSYMs too. You can now continue with these answers in mind.')
say("Got it: CHANGELOG.md, macOS and Linux, and dSYMs attached.", "tool_use")
q4 = "Should I tag v1.0 now?"
ask("t3", [{"question": q4, "header": "Tag", "multiSelect": False, "options": [{"label": "Yes"}, {"label": "Not yet"}]}],
    "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, "
    "the new_string was NOT written to the file). STOP what you are doing and wait for the user to tell you how to proceed.",
    error=True)
add({"type": "user", "message": {"role": "user", "content": "not yet, what's left?"}})
say("Only the version bump.", "tool_use")
q5 = "Bump to which version?"
ask("t4", [{"question": q5, "header": "Version", "multiSelect": False, "options": [{"label": "1.0.0"}, {"label": "0.9.0"}]}],
    None)
with open(os.path.join(proj, sid + ".jsonl"), "w") as f:
    f.writelines(json.dumps(l) + "\n" for l in lines)
print(sid)
PY
