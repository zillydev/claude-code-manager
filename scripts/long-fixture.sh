#!/usr/bin/env bash
# One long session for the long-transcript states: N turns (default 2,000) of every block kind the pane draws, a
# 2,000-line tool result and two real PNGs. Fixed ids, times and mtime under DIR/work: two runs write the same bytes.
set -euo pipefail
[[ $# -eq 1 || ($# -eq 3 && "$2" == --turns) ]] || { echo "usage: $0 CLAUDE_CONFIG_DIR [--turns N]" >&2; exit 1; }

CLAUDE_CONFIG_DIR="$1" "$(dirname "$0")/fake-claude" --check-sandbox || exit 2
python3 -I - "$1" "${3:-2000}" <<'PY'
import base64, json, os, re, struct, sys, uuid, zlib
from datetime import datetime, timedelta, timezone

root, turns = os.path.abspath(sys.argv[1]), int(sys.argv[2])
cwd = os.path.join(root, "work")
os.makedirs(cwd, exist_ok=True)
proj = os.path.join(root, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
os.makedirs(proj, exist_ok=True)
NS = uuid.UUID("0a9f3c62-81d4-4b57-b6e1-4d4d4d4d4d4d")
sid = str(uuid.uuid5(NS, "long"))
MODEL = "claude-opus-5-5"
clock = [datetime(2026, 10, 1, 8, 0, tzinfo=timezone.utc)]
lines = []


def png(w, h, tint):
    """A w×h RGB gradient as a real PNG: zlib at a fixed level is deterministic, so the bytes are too."""
    rows = b"".join(b"\0" + bytes(v for x in range(w) for v in ((x * 255) // w, (y * 255) // h, tint)) for y in range(h))
    chunk = lambda kind, body: struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def line(kind, body):
    clock[0] += timedelta(seconds=5)
    l = {"parentUuid": lines[-1]["uuid"] if lines else None, "isSidechain": False, "userType": "external", "cwd": cwd,
         "sessionId": sid, "version": "2.1.330", "type": kind, **body, "uuid": str(uuid.uuid5(NS, f"line-{len(lines)}")),
         "timestamp": clock[0].isoformat(timespec="milliseconds").replace("+00:00", "Z")}
    lines.append(l)


def prompt(content):
    line("user", {"message": {"role": "user", "content": content}})


def say(turn, block, stop="end_turn"):
    line("assistant", {"requestId": f"req_long{turn}", "message": {
        "model": MODEL, "id": f"msg_long{turn}", "type": "message", "role": "assistant", "content": [block],
        "stop_reason": stop, "stop_sequence": None}})


def call(turn, name, tool_input, content, result):
    tid = f"toolu_long{turn}"
    say(turn, {"type": "tool_use", "id": tid, "name": name, "input": tool_input, "caller": {"type": "direct"}}, "tool_use")
    line("user", {"message": {"role": "user", "content": [{"type": "tool_result", "content": content, "tool_use_id": tid}]},
                  "toolUseResult": result})
    say(f"{turn}r", {"type": "text", "text": f"Done with turn {turn}'s {name} call."})


def image(data):
    return {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": base64.b64encode(data).decode()}}


def bash(turn, command, out):
    call(turn, "Bash", {"command": command, "description": f"Run step {turn}"}, out,
         {"stdout": out, "stderr": "", "interrupted": False, "isImage": False})


def markdown(t):
    say(t, {"type": "thinking", "thinking": f"Turn {t} asks about the build; answer in markdown.", "signature": "sig"})
    say(t, {"type": "text", "text": f"## Step {t}\n\nStep {t} reads its inputs, then **writes** step {t + 1}'s. See "
                                    f"[the notes](https://example.com/notes/{t}).\n\n- one input\n- two outputs\n"
                                    f"  - a log\n  - a [cache](https://example.com/cache)\n"})


def code(t):
    say(t, {"type": "text", "text": f"Step {t} in Rust:\n\n```rust\nfn step_{t}(input: &str) -> String {{\n"
                                    f"    input.lines().map(str::trim).collect::<Vec<_>>().join(\"\\n\")\n}}\n```\n"})


def read(t):
    body = "".join(f"line {n} of src/step_{t}.rs\n" for n in range(1, 13))
    numbered = "".join(f"{n:>6}\t{l}\n" for n, l in enumerate(body.splitlines(), 1))
    path = os.path.join(cwd, f"src/step_{t}.rs")
    call(t, "Read", {"file_path": path}, numbered,
         {"type": "text", "file": {"filePath": path, "content": body, "numLines": 12, "startLine": 1, "totalLines": 12}})


def edit(t):
    path = os.path.join(cwd, f"src/step_{t}.rs")
    old, new = f"let n = {t};", f"let n = {t + 1};"
    call(t, "Edit", {"file_path": path, "old_string": old, "new_string": new, "replace_all": False},
         f"The file {path} has been updated. Here's the result of running `cat -n` on a snippet of the edited file:\n"
         f"     3\t{new}",
         {"filePath": path, "oldString": old, "newString": new, "originalFile": f"fn main() {{\n    {old}\n}}\n",
          "structuredPatch": [{"oldStart": 2, "oldLines": 1, "newStart": 2, "newLines": 1,
                               "lines": [f"-    {old}", f"+    {new}"]}], "userModified": False, "replaceAll": False})


def write(t):
    path = os.path.join(cwd, f"notes/step_{t}.md")
    content = f"# Step {t}\n\nWritten by turn {t}.\n"
    call(t, "Write", {"file_path": path, "content": content}, f"File created successfully at: {path}",
         {"type": "create", "filePath": path, "content": content, "structuredPatch": []})


def table(t):
    head = "| " + " | ".join(f"Col {c}" for c in range(1, 13)) + " |"
    rule = "|" + "---|" * 12
    rows = ["| " + " | ".join(f"r{r}c{c}·{t}" for c in range(1, 13)) + " |" for r in range(1, 5)]
    say(t, {"type": "text", "text": f"Twelve columns for step {t}:\n\n" + "\n".join([head, rule, *rows])})


def no_break(t):
    say(t, {"type": "text", "text": f"The digest for step {t} is:\n\n" + f"{t:04d}abcdef" * 240})


def short(t):
    say(t, {"type": "text", "text": f"Yes: step {t} runs after step {t - 1}."})


CYCLE = [("Explain step {t}.", markdown), ("Show step {t} as code.", code),
         ("Run step {t}.", lambda t: bash(t, f"make step-{t}", f"step {t}: ok\n3 files")),
         ("Read step {t}'s source.", read), ("Bump step {t}'s counter.", edit), ("Write notes for step {t}.", write),
         ("Tabulate step {t}.", table), ("Give step {t}'s digest.", no_break), ("Does step {t} follow?", short)]
shot, pasted = png(96, 96, 40), png(160, 100, 200)

for t in range(turns):
    # The 2,000-line result and the images come once each, early, so a short run has them too.
    if t == 3:
        prompt(f"Turn {t}: run the full log.")
        bash(t, "make log", "".join(f"log line {n}: step {t} ok\n" for n in range(1, 2001)))
    elif t == 5:
        prompt([image(pasted), {"type": "text", "text": f"[Image #1] Turn {t}: what is in this screenshot?"}])
        say(t, {"type": "text", "text": "A gradient from dark to bright, 160 by 100 pixels."})
    elif t == 7:
        path = os.path.join(cwd, "shot.png")
        prompt(f"Turn {t}: read the screenshot.")
        call(t, "Read", {"file_path": path}, [image(shot)],
             {"type": "image", "file": {"base64": base64.b64encode(shot).decode(), "type": "image/png",
                                        "originalSize": len(shot)}})
    else:
        text, write_turn = CYCLE[t % len(CYCLE)]
        prompt(f"Turn {t}: " + text.format(t=t))
        write_turn(t)

path = os.path.join(proj, sid + ".jsonl")
with open(path, "w") as f:
    f.writelines(json.dumps(l) + "\n" for l in lines)
os.utime(path, (clock[0].timestamp(), clock[0].timestamp()))
print(sid)
PY
