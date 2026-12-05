#!/usr/bin/env bash
# scripts/fake-claude in a temp CLAUDE_CONFIG_DIR: each scenario against the recordings in crates/app/src/chat/testdata
# and the app's parser; its refusal, its holds through scripts/hold and sandbox-cleanup, its clock, the chat fixtures.
set -euo pipefail

CHECKOUT="$(cd "$(dirname "$0")/../.." && pwd -P)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

for v in $(compgen -e); do
  if [[ "$v" == CLAUDE* ]]; then unset "$v"; fi
done

cargo build -q -p claude-code-manager-cli --manifest-path "$CHECKOUT/Cargo.toml"

python3 -I - "$CHECKOUT" "$TMP" <<'PY'
import base64, hashlib, importlib.machinery, importlib.util, json, os, pwd, re, select, shutil, stat, struct
import subprocess, sys, uuid, zlib
from datetime import datetime, timedelta, timezone

checkout, tmp = sys.argv[1:]
FAKE = os.path.join(checkout, "scripts", "fake-claude")
sys.dont_write_bytecode = True
_loader = importlib.machinery.SourceFileLoader("fake_claude", FAKE)
fake = importlib.util.module_from_spec(importlib.util.spec_from_loader("fake_claude", _loader))
_loader.exec_module(fake)
DATA = os.path.join(checkout, "crates", "app", "src", "chat", "testdata")
CONFIG = os.path.join(tmp, "config")
CWD = os.path.join(tmp, "work dir")
os.makedirs(CWD)
# Lines the real CLI sends that the fake leaves out; the app reads none of them.
NOISE = {"system:status", "system:commands_changed", "system:thinking_tokens", "rate_limit_event"}
failures = []


def check(cond, what):
    if not cond:
        failures.append(what)
        print(f"FAIL {scenario}: {what}", file=sys.stderr)
    return cond


def sig(line):
    t = line.get("type")
    if t == "system":
        return f"system:{line.get('subtype')}" + (f":{line['state']}" if "state" in line else "")
    if t == "command_lifecycle":
        return f"command_lifecycle:{line['state']}"
    if t == "stream_event":
        e = line["event"]
        tail = (e.get("content_block") or {}).get("type") or (e.get("delta") or {}).get("type") or ""
        return f"stream_event:{e['type']}" + (f":{tail}" if e["type"].startswith("content_block") else "")
    if t == "control_request":
        return f"control_request:{line['request'].get('subtype')}"
    if t == "result":
        return f"result:{line['subtype']}:{'error' if line['is_error'] else 'ok'}"
    return t


def shape(lines):
    out = []
    for s in (sig(l) for l in lines):
        if s in NOISE or (out and s == out[-1] and s.startswith("stream_event:content_block_delta")):
            continue
        out.append(s)
    return out


def recording(name, direction="stdout"):
    """One stream of a recording (`{"t", "stdin"|"stdout"|...: raw line}`), parsed; the meta line has none."""
    lines = []
    for raw in open(os.path.join(DATA, name)):
        d = json.loads(raw)
        if isinstance(d.get(direction), str):
            lines.append(json.loads(d[direction]))
    return lines


def text_of_deltas(lines, kind):
    return "".join(l["event"]["delta"].get("text", l["event"]["delta"].get("thinking", "")) for l in lines
                   if sig(l) == f"stream_event:content_block_delta:{kind}")


def turn_of(lines, command_uuid):
    """The recorded lines of one prompt's turn: from the state change that starts it to the idle that ends it."""
    start = next(i for i, l in enumerate(lines) if l.get("command_uuid") == command_uuid)
    if sig(lines[start - 1]) == "system:session_state_changed:running":
        start -= 1
    end = next(i for i, l in enumerate(lines) if i > start and l.get("command_uuid") == command_uuid
               and l["state"] in ("completed", "cancelled"))
    end = next(i for i, l in enumerate(lines) if i > end and sig(l) == "system:session_state_changed:idle")
    return lines[start:end + 1]


def fake_env(config=CONFIG, **extra):
    """The environment a host gives the stand-in; config=None leaves CLAUDE_CONFIG_DIR unset."""
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE", "FAKE_CLAUDE", "PROOF_"))}
    env["CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS"] = "1"
    if config is not None:
        env["CLAUDE_CONFIG_DIR"] = config
    return env | extra


class Fake:
    def __init__(self, *args, cwd=CWD, config=CONFIG, env=None, print_mode=True):
        mode = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
                "--include-partial-messages", "--replay-user-messages", "--permission-prompt-tool", "stdio",
                "--dangerously-skip-permissions"] if print_mode else []
        self.p = subprocess.Popen([FAKE, *mode, *args], cwd=cwd, env=env or fake_env(config),
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.seen = []
        self.buf = b""

    def send(self, obj):
        self.p.stdin.write(json.dumps(obj) + "\n")
        self.p.stdin.flush()

    def prompt(self, text, sid):
        u = str(uuid.uuid4())
        self.send({"type": "user", "uuid": u, "session_id": sid, "parent_tool_use_id": None,
                   "message": {"role": "user", "content": text}})
        return u

    def until(self, pred):
        """Read stdout lines up to the first that satisfies pred; a hang is a failure, not a wait forever."""
        got = []
        fd = self.p.stdout.fileno()
        while True:
            while b"\n" not in self.buf:
                if not select.select([fd], [], [], 10)[0]:
                    raise SystemExit(f"FAIL {scenario}: no stdout line for 10 s after {[sig(l) for l in got[-3:]]}")
                chunk = os.read(fd, 65536)
                if not chunk:
                    raise SystemExit(f"FAIL {scenario}: stdout ended after {[sig(l) for l in got[-3:]]}")
                self.buf += chunk
            raw, self.buf = self.buf.split(b"\n", 1)
            line = json.loads(raw)
            got.append(line)
            self.seen.append(line)
            if pred(line):
                return got

    def idle(self):
        return self.until(lambda l: sig(l) == "system:session_state_changed:idle")

    def drain(self):
        """The stdout lines already written. The stand-in flushes before it reports a hold, so after `hold wait`
        these are every line before the hold."""
        got = []
        fd = self.p.stdout.fileno()
        while True:
            while b"\n" in self.buf:
                raw, self.buf = self.buf.split(b"\n", 1)
                got.append(json.loads(raw))
            if not select.select([fd], [], [], 0)[0]:
                break
            chunk = os.read(fd, 65536)
            if not chunk:
                break
            self.buf += chunk
        self.seen += got
        return got

    def exited(self, timeout=10):
        try:
            return self.p.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            self.p.kill()
            self.p.wait()
            return "still running"

    def close(self):
        self.p.stdin.close()
        rest = [json.loads(l) for l in (self.buf + self.p.stdout.buffer.read()).splitlines()]
        self.seen += rest
        code = self.p.wait(timeout=10)
        return code, rest, self.p.stderr.read()


def session_file(sid, root=CONFIG):
    return next(os.path.join(d, n) for d, _, ns in os.walk(os.path.join(root, "projects")) for n in ns
                if n == sid + ".jsonl")


def file_lines_in(root, sid):
    return [json.loads(l) for l in open(session_file(sid, root))]


def file_lines(sid):
    return file_lines_in(CONFIG, sid)


def ccm_read(root, sid):
    return subprocess.run(["cargo", "run", "-q", "--manifest-path", os.path.join(checkout, "Cargo.toml"), "-p",
                           "claude-code-manager-cli", "--bin", "ccm", "--", "session", "read", session_file(sid, root),
                           "--budget", "none"], capture_output=True, text=True)


def classify(line):
    """crates/core/src/session/status.rs `Line::of`, for the shapes the fake writes."""
    if "timestamp" not in line or line.get("isMeta") or line["type"] not in ("user", "assistant"):
        return None
    m = line["message"]
    if line["type"] == "user":
        c = m["content"]
        texts = [c] if isinstance(c, str) else [b.get("text", "") for b in c if b.get("type") == "text"]
        if any(t.startswith("[Request interrupted by user") for t in texts):
            return "Interrupt"
        if isinstance(c, list) and any(b.get("type") == "tool_result" for b in c):
            return "ToolResult"
        return "Prompt"
    if m.get("model") == "<synthetic>" and not line.get("isApiErrorMessage"):
        return None
    if line.get("isApiErrorMessage"):
        return "ApiError"
    if m.get("stop_reason") in ("tool_use", "pause_turn", None):
        return "Question" if any(b.get("name") == "AskUserQuestion" for b in m["content"]) else "Continues"
    return "Reply"


def check_file(sid, prompts, stdout, classes, texts):
    lines = file_lines(sid)
    uuids = [l["uuid"] for l in lines]
    check(len(set(uuids)) == len(uuids), "file uuids are unique")
    check(all(b["parentUuid"] == a["uuid"] for a, b in zip(lines, lines[1:])), "each line's parentUuid is the line before")
    for l in lines:
        check(l["sessionId"] == sid and l["cwd"] and re.match(r"\d{4}-\d\d-\d\dT[\d:.]+Z$", l["timestamp"]),
              f"line {l['uuid']} has sessionId, cwd and a timestamp")
    by_uuid = {l["uuid"]: l for l in lines}
    for p in prompts:
        check(by_uuid.get(p, {}).get("type") == "user", f"prompt {p} is a user line in the file")
    for l in stdout:
        # A local command's <synthetic> answer is on stdout only; the file holds it as a system/local_command line.
        if l.get("type") == "assistant" and l["message"]["model"] != "<synthetic>":
            check(l["uuid"] in by_uuid and by_uuid[l["uuid"]]["type"] == "assistant",
                  f"assistant event {l['uuid']} is a line in the file")
        if l.get("type") == "user" and not l.get("isReplay"):
            check(l["uuid"] in by_uuid, f"user event {l['uuid']} is a line in the file")
    got = [c for c in map(classify, lines) if c]
    check(got == classes, f"file classifies as {classes}, got {got}")
    shown = ccm_read(CONFIG, sid)
    check(shown.returncode == 0, f"the session reader reads the file: {shown.stderr.strip()}")
    for t in texts:
        check(t in shown.stdout, f"the session reader shows {t!r}")


def init(f):
    f.send({"type": "control_request", "request_id": "init-1", "request": {"subtype": "initialize"}})
    r = f.until(lambda l: l.get("type") == "control_response")[-1]["response"]
    check(r["subtype"] == "success" and r["request_id"] == "init-1" and r["response"]["session_state"] == "idle",
          "initialize gets a success control_response")


def request_waits(recorded):
    """A recorded question turn as the CLI streams it when the answer takes a while (interrupt-question.jsonl): the
    message ends while the request waits. question.jsonl and its kin were answered within a millisecond, before it did."""
    lines = list(recorded)
    ask = next(i for i, l in enumerate(lines) if l.get("type") == "control_request")
    stop = next(i for i in range(ask, len(lines)) if sig(lines[i]) == "stream_event:content_block_stop:")
    end = next(i for i in range(stop, len(lines)) if sig(lines[i]) == "stream_event:message_delta")
    moved = lines[end:end + 2]
    return lines[:stop + 1] + moved + lines[stop + 1:end] + lines[end + 2:]


def same_shape(got, recorded, what):
    check(shape(got) == shape(recorded), f"{what} matches the recording\n  got      {shape(got)}\n  recorded {shape(recorded)}")


ask_rec = recording("question.jsonl")
queue_rec = recording("interrupt-queue-model.jsonl")
local_rec = recording("local-commands.jsonl")
think_rec = recording("thinking.jsonl")
# A text block cut by an interrupt: its line, the marker, then its stop.
cut_rec = recording("turn-interrupt-text.jsonl")
cut_turn = turn_of(cut_rec, next(l["command_uuid"] for l in cut_rec if l.get("type") == "command_lifecycle"))
cut_tail = cut_turn[next(i for i, l in enumerate(cut_turn) if "still_queued" in json.dumps(l)):-1]

# --- echo, then a resume in another process from another cwd ---
scenario = "echo"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p1 = f.prompt("hello there", sid)
turn = f.idle()
same_shape(turn, turn_of(think_rec, think_rec[2]["command_uuid"]), "a thinking-then-text turn")
check([l["event"]["delta"]["thinking"] for l in turn if sig(l) == "stream_event:content_block_delta:thinking_delta"]
      and not "".join(l["event"]["delta"]["thinking"] for l in turn if sig(l) == "stream_event:content_block_delta:thinking_delta")
      and any(sig(l) == "system:thinking_tokens" for l in turn),
      "thinking streams as the default display does: empty deltas beside thinking_tokens counts")
deltas = [l["event"]["delta"]["text"] for l in turn if sig(l) == "stream_event:content_block_delta:text_delta"]
check(len(deltas) >= 3 and "".join(deltas) == "Echo: hello there", f"the echo streams in 3+ deltas: {deltas}")
check([l for l in turn if l.get("type") == "user"][0]["uuid"] == p1 and turn[1]["command_uuid"] == p1,
      "the replay and the lifecycle carry the prompt's uuid")
check(next(l for l in turn if l.get("type") == "result")["result"] == "Echo: hello there", "the result text is the reply")
code, rest, err = f.close()
check(code == 0 and rest == [], f"stdin EOF exits 0 with nothing more said: {code} {rest} {err}")
check(os.path.dirname(session_file(sid)).endswith(re.sub(r"[^A-Za-z0-9]", "-", os.path.realpath(CWD))),
      "a new session lands in the cwd's project dir")

scenario = "resume"
f = Fake("--resume", sid, cwd=tmp)
init(f)
p2 = f.prompt("and again", sid)
f.idle()
code, _, _ = f.close()
check(code == 0, "resume exits 0")
check_file(sid, [p1, p2], f.seen, ["Prompt", "Reply", "Reply", "Prompt", "Reply", "Reply"],
           ["hello there", "Echo: hello there", "Echo: and again"])
check(len({os.path.dirname(session_file(sid))}) == 1 and file_lines(sid)[3]["parentUuid"] == file_lines(sid)[2]["uuid"],
      "resume appends to the existing file, chained to its last line")
f = Fake("--resume", str(uuid.uuid4()))
code, _, err = f.close()
check(code == 1 and "No conversation found" in err, "resuming an unknown id fails as the real CLI does")

# --- ask, answered ---
scenario = "ask"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("ask me something", sid)
asked = f.until(lambda l: l.get("type") == "control_request")
req = asked[-1]
check(req["request"]["tool_name"] == "AskUserQuestion" and len(req["request"]["input"]["questions"]) == 1
      and len(req["request"]["input"]["questions"][0]["options"]) == 2
      and not req["request"]["input"]["questions"][0]["multiSelect"], "one single-select question with two options")
asked += f.until(lambda l: sig(l) == "stream_event:message_stop")
tool_line = next(l for l in asked if l.get("type") == "assistant")
check(file_lines(sid)[-1]["uuid"] == tool_line["uuid"], "the tool_use line is in the file while the question waits")
q = req["request"]["input"]["questions"][0]
answer = {"type": "control_response", "response": {"subtype": "success", "request_id": req["request_id"], "response": {
    "behavior": "allow", "updatedInput": {**req["request"]["input"], "answers": {q["question"]: q["options"][1]["label"]}}}}}
f.send(answer)
rest = f.idle()
recorded = [l for l in ask_rec if l.get("type") != "control_response" or "behavior" in (l["response"].get("response") or {})]
same_shape(asked + rest, request_waits(turn_of(recorded, recorded[1]["command_uuid"])), "a question turn")
reply = next(l for l in rest if l.get("type") == "result")["result"]
check(q["options"][1]["label"] in reply, f"the reply names the answer: {reply!r}")
f.close()
check_file(sid, [p], f.seen, ["Prompt", "Question", "ToolResult", "Reply", "Reply"], ["ask me something", "AskUserQuestion"])
tool_result = file_lines(sid)[2]["message"]["content"][0]
check(tool_result["tool_use_id"] == req["request"]["tool_use_id"] and q["options"][1]["label"] in tool_result["content"],
      "the tool_result carries the chosen answer")

# --- ask, declined ---
scenario = "ask-deny"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("ask again", sid)
req = f.until(lambda l: l.get("type") == "control_request")[-1]
f.send({"type": "control_response", "response": {"subtype": "success", "request_id": req["request_id"],
                                                 "response": {"behavior": "deny", "message": "The user dismissed the question."}}})
rest = f.idle()
check("declined" in next(l for l in rest if l.get("type") == "result")["result"], "the reply says the question was declined")
f.close()
check_file(sid, [p], f.seen, ["Prompt", "Question", "ToolResult", "Reply", "Reply"], ["ask again"])
check(file_lines(sid)[2]["message"]["content"][0].get("is_error") is True, "a declined question is an error tool_result")

# --- hold, a prompt queued behind it, then the interrupt ---
scenario = "hold"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("hold the line", sid)
held = f.until(lambda l: sig(l) == "stream_event:content_block_delta:text_delta" and "half before" in l["event"]["delta"]["text"])
check(not any(sig(l) == "stream_event:content_block_stop" for l in held) and not any(l.get("type") == "assistant" for l in held),
      "the held block is streamed without a stop or a file line")
q2 = f.prompt("after the hold", sid)
queued = f.until(lambda l: l.get("type") == "command_lifecycle")
check(queued[-1]["state"] == "queued" and queued[-1]["command_uuid"] == q2, "a prompt mid-turn is queued")
f.send({"type": "control_request", "request_id": "int-1", "request": {"subtype": "interrupt"}})
tail = f.until(lambda l: sig(l) == "command_lifecycle:cancelled")
same_shape(tail, cut_tail, "an interrupt's tail cutting a text block, up to its cancelled")
cut = [l for l in tail if l.get("type") == "assistant"]
streamed = "".join(l["event"]["delta"]["text"] for l in held if sig(l) == "stream_event:content_block_delta:text_delta")
check(len(cut) == 1 and cut[0]["message"]["content"][0]["text"] == streamed,
      f"the cut block's line holds exactly what streamed: {cut and cut[0]['message']['content']}")
lines = file_lines(sid)
at = next((i for i, l in enumerate(lines) if cut and l["uuid"] == cut[0]["uuid"]), -1)
check(at > 0 and lines[at + 1]["message"]["content"][0]["text"] == fake.INTERRUPT_MARK,
      "in the file the cut block's line, then the marker")
check(tail[0]["response"]["request_id"] == "int-1" and tail[0]["response"]["response"]["still_queued"] == [q2],
      "the interrupt is answered with the queued prompt")
res = next(l for l in tail if l.get("type") == "result")
check(res["subtype"] == "error_during_execution" and res["is_error"] is True and "result" not in res,
      "an interrupted turn ends in error_during_execution with no text")
after = f.idle()
check((after[0].get("state"), after[0].get("command_uuid")) == ("started", q2)
      and sum(sig(l).startswith("system:session_state_changed") for l in after) == 1,
      f"the queued prompt starts straight after cancelled, with one idle at the end: {shape(after)[:3]}")
check(next(l for l in after if l.get("type") == "result")["result"] == "Echo: after the hold", "the queued prompt runs")
code, _, _ = f.close()
check(code == 0, "exit 0")
check_file(sid, [p, q2], f.seen, ["Prompt", "Continues", "Interrupt", "Prompt", "Reply", "Reply"], ["hold the line", "after the hold"])

# --- reply: turn-reply.jsonl's four messages, the lines that draw nothing between them, a summarized thinking block ---
scenario = "reply"
reply_rec = recording("turn-reply.jsonl")
reply_file = recording("turn-reply.jsonl", "file")


def after_prompt(lines):
    """The reply's session lines, from its first message's: each message line's kind, and each attachment's type."""
    start = next(i for i, l in enumerate(lines) if l.get("type") == "assistant")
    out = []
    for l in lines[start:]:
        if l.get("type") == "attachment":
            out.append(f"attachment:{l['attachment']['type']}")
        elif l.get("type") == "assistant":
            out.append(f"assistant:{l['message']['content'][0]['type']}")
        elif l.get("type") == "user":
            out.append("user:tool_result")
    return out


sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
# turn-reply.jsonl was recorded with summaries asked for; the stand-in draws them only then.
f.send({"type": "control_request", "request_id": "display", "request": {"subtype": "set_max_thinking_tokens", "thinking_display": "summarized"}})
f.until(lambda l: l.get("type") == "control_response")
p = f.prompt("reply please", sid)
turn = f.idle()
same_shape(turn, turn_of(reply_rec, reply_rec[next(i for i, l in enumerate(reply_rec) if l.get("type") == "command_lifecycle")]["command_uuid"]),
           "a reply of four messages")
check(after_prompt(file_lines(sid)) == after_prompt(reply_file),
      f"its file lines after the prompt are turn-reply's\n  got      {after_prompt(file_lines(sid))}\n  recorded {after_prompt(reply_file)}")
thinking = next(l for l in file_lines(sid) if l.get("type") == "assistant" and l["message"]["content"][0]["type"] == "thinking")
recorded = next(l for l in reply_file if l.get("type") == "assistant" and l["message"]["content"][0]["type"] == "thinking")
check(thinking["message"]["content"][0]["thinking"] == text_of_deltas(turn, "thinking_delta") != ""
      and thinking["message"]["content"][0]["signature"][:24] == recorded["message"]["content"][0]["signature"][:24],
      "its thinking streams a summary and is signed as a `thinking` summary, as turn-reply's is")
calls = [l["message"]["content"][0]["name"] for l in file_lines(sid) if l.get("type") == "assistant"
         and l["message"]["content"][0]["type"] == "tool_use"]
check(calls == ["Read", "Edit", "Bash"], f"Read, Edit, Bash: {calls}")
edit_deltas = [l for l in turn if sig(l) == "stream_event:content_block_delta:input_json_delta"]
check(len(edit_deltas) > 20, f"the Edit's input streams in many deltas: {len(edit_deltas)}")
f.close()

scenario = "generate_session_title"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("Fix the flaky login test in auth_test.rs", sid)
f.idle()
def titled(rid, description, persist=True):
    f.send({"type": "control_request", "request_id": rid,
            "request": {"subtype": "generate_session_title", "description": description, "persist": persist}})
    r = f.until(lambda l: l.get("type") == "control_response" and l["response"]["request_id"] == rid)[-1]["response"]
    return r["response"]["title"]
ai = lambda: [l for l in file_lines(sid) if l.get("type") == "ai-title"]
check(titled("t1", " short  ") is None and ai() == [], "a description under 10 characters names nothing")
check(titled("t2", "Fix the flaky login test in auth_test.rs", persist=False) == "Titled Fix the flaky login" and ai() == [],
      "without persist the title is only answered")
check(titled("t3", "Fix the flaky login test in auth_test.rs") == "Titled Fix the flaky login", "persist answers the title")
check(ai() == [{"type": "ai-title", "aiTitle": "Titled Fix the flaky login", "sessionId": sid}],
      f"and writes it as the ai-title line, unchained as Claude writes it: {ai()}")
with open(session_file(sid), "a") as out:
    out.write(json.dumps({"type": "custom-title", "customTitle": "My rename", "sessionId": sid}) + "\n")
check(titled("t4", "Something else entirely, please") == "My rename" and len(ai()) == 1, "a rename comes back untouched")
f.close()

scenario = "reply lines=2000"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("reply lines=2000", sid)
f.idle()
write = next(l["message"]["content"][0] for l in file_lines(sid) if l.get("type") == "assistant"
             and l["message"]["content"][0].get("name") == "Write")
check(write["input"]["content"].count("\n") == 2000, "the Edit becomes a 2,000-line Write")
f.close()

# --- /context, a local command ---
scenario = "context"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("/context", sid)
turn = f.idle()
ctx = next(l["command_uuid"] for l in local_rec if l.get("type") == "command_lifecycle" and
           any(x.get("uuid") == l["command_uuid"] and "/context" in str(x.get("message")) for x in local_rec))
same_shape(turn, turn_of(local_rec, ctx), "a local command")
res = next(l for l in turn if l.get("type") == "result")
check(res["num_turns"] == 0 and not res["is_error"] and res["result"].startswith("## Context Usage"), "a markdown result with no model turn")
check(not any(l.get("type") == "stream_event" for l in turn), "no model stream")
f.close()
check_file(sid, [p], f.seen, ["Prompt"], ["/context"])
recorded = [l for l in recording("local-commands.jsonl", "file") if l.get("promptId") or l.get("subtype") == "local_command"]
want = [(l["type"], l.get("subtype"), bool(l.get("isMeta"))) for l in recorded[recorded.index(next(
    l for l in recorded if "/context" in str((l.get("message") or {}).get("content")))) - 1:][:3]]
lines = file_lines(sid)
check([(l["type"], l.get("subtype"), bool(l.get("isMeta"))) for l in lines[-3:]] == want
      and lines[-1]["content"].startswith("<local-command-stdout>## Context Usage"),
      f"the file holds what the real CLI writes for /context: {want}")

# --- fail ---
scenario = "fail"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("fail please", sid)
turn = f.idle()
check(shape(turn) == ["system:session_state_changed:running", "command_lifecycle:queued", "command_lifecycle:started",
                      "system:init", "user", "assistant", "result:success:error", "command_lifecycle:cancelled",
                      "system:session_state_changed:idle"], f"an API failure's shape (queue-failed.jsonl): {shape(turn)}")
res = next(l for l in turn if l.get("type") == "result")
check(res["is_error"] is True and "API Error" in res["result"], "the result is an error with its text")
f.close()
check_file(sid, [p], f.seen, ["Prompt", "ApiError"], ["fail please"])

# --- crash ---
scenario = "crash"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("crash now", sid)
code, rest, err = f.close()
check(code == 1, f"exits 1: {code}")
check("crashed mid-turn" in err, f"says why on stderr: {err!r}")
check(not any(l.get("type") == "result" for l in f.seen) and any(sig(l) == "stream_event:message_start" for l in f.seen),
      "dies mid-turn, after the stream began and before any result")
check_file(sid, [p], f.seen, ["Prompt"], ["crash now"])

# --- error KIND: each failure as the errors-*.jsonl recordings and the probes show it ---
def synthetic_of(lines):
    return next(l for l in lines if l.get("type") == "assistant" and l.get("is_api_error_message"))


FAILED = ["system:session_state_changed:running", "command_lifecycle:queued", "command_lifecycle:started", "system:init",
          "user", "assistant", "result:success:error", "command_lifecycle:cancelled", "system:session_state_changed:idle"]
KINDS = {  # kind: (recording, or None for a probe's shape; error; status; stop_reason; text's start)
    "server": ("errors-server.jsonl", "server_error", 500, "stop_sequence", "API Error: 500"),
    "limit": ("errors-rate-limit.jsonl", "rate_limit", 429, "stop_sequence", "You've hit your 5-hour limit"),
    "limit-reset": ("errors-rate-limit.jsonl", "rate_limit", 429, "stop_sequence", "You've hit your 5-hour limit"),
    "limit-tomorrow": ("errors-rate-limit.jsonl", "rate_limit", 429, "stop_sequence", "You've hit your 5-hour limit"),
    "auth": (None, "authentication_failed", None, "stop_sequence", "Not logged in · Please run /login"),
    "api-key": (None, "authentication_failed", None, "stop_sequence", "Invalid API key · Fix external API key"),
    "too-long": ("errors-too-long.jsonl", "invalid_request", 400, "stop_sequence", "Prompt is too long"),
    "refusal": (None, "invalid_request", 400, "refusal", "API Error: Haiku 5.5's safeguards flagged this message."),
}
for kind, (rec, error, status, stop, start) in KINDS.items():
    scenario = f"error {kind}"
    sid = str(uuid.uuid4())
    f = Fake("--session-id", sid)
    init(f)
    p = f.prompt(f"error {kind}", sid)
    turn = f.idle()
    want = FAILED[:5] + (["system:model_refusal_no_fallback"] if kind == "refusal" else []) + FAILED[5:]
    check(shape(turn) == want, f"the failed turn's shape: {shape(turn)}")
    syn, res = synthetic_of(turn), next(l for l in turn if l.get("type") == "result")
    if rec:
        recorded = synthetic_of(recording(rec))
        check(set(recorded) <= set(syn), f"the synthetic message's keys are {rec}'s: missing {set(recorded) - set(syn)}")
        rres = next(l for l in recording(rec) if l.get("type") == "result")
        check(all(res.get(k) == rres.get(k) for k in ("terminal_reason", "api_error_status", "api_error_type", "api_error")),
              f"the result's failure fields are {rec}'s")
        if error == "rate_limit":
            info = syn["api_error_params"]["rate_limit_info"]
            check(set(recorded["api_error_params"]["rate_limit_info"]) <= set(info), "the limit's rate_limit_info keys")
            ahead = info["resetsAt"] - datetime.now(timezone.utc).timestamp()
            if kind == "limit-tomorrow":
                at = datetime.fromtimestamp(info["resetsAt"])
                check((at.date() - datetime.now().date()).days == 1 and (at.hour, at.minute) == (9, 0), f"resetsAt 9:00 AM tomorrow: {at}")
            else:
                check(7000 < ahead < 7300 if kind == "limit" else -3700 < ahead < -3500, f"resetsAt by the wall clock: {ahead}")
    if kind == "refusal":
        refused = next(l for l in turn if sig(l) == "system:model_refusal_no_fallback")
        check(refused["refused_user_message_uuid"] == p and refused["api_refusal_category"] == "cyber", "the probe's refusal line")
    check((syn["error"], syn["api_error_status"], syn["message"]["stop_reason"]) == (error, status, stop)
          and syn["message"]["model"] == "<synthetic>" and syn["message"]["content"][0]["text"].startswith(start)
          and syn["user_message_uuids"] == [p], f"the synthetic message's fields: {syn}")
    check(res["is_error"] and res["result"] == syn["message"]["content"][0]["text"] and res["stop_reason"] == stop,
          "the result repeats its text")
    line = next(l for l in file_lines(sid) if l.get("isApiErrorMessage"))
    check(line["error"] == error and line["apiErrorStatus"] == status and "is_api_error_message" not in line,
          "the file's synthetic line is camelCase")
    f.close()
    check_file(sid, [p], f.seen, ["Prompt", "ApiError"], [f"error {kind}"])

scenario = "error killed"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("error killed", sid)
code, rest, err = f.close()
check(code == -9 and err == "", f"killed by SIGKILL, saying nothing: {code} {err!r}")
seen = shape(f.seen)
check("stream_event:content_block_delta:text_delta" in seen and not any(l.get("type") == "result" for l in f.seen),
      f"dies with text streaming, before any result: {seen}")
kept = [l for l in file_lines(sid) if l["type"] == "assistant"]
check([b["type"] for l in kept for b in l["message"]["content"]] == ["thinking"], "the file holds the finished thinking block alone")

# --- the refusal: a config dir that is not a sandbox, before stdin is read ---
REAL_ROOT = os.path.join(pwd.getpwuid(os.getuid()).pw_dir, ".claude")
REFUSAL = "fake-claude: CLAUDE_CONFIG_DIR must name a sandbox apart from the real ~/.claude\n"
HOME_ELSEWHERE = os.path.join(tmp, "home")
os.makedirs(HOME_ELSEWHERE)
os.symlink(REAL_ROOT, os.path.join(tmp, "link-to-real"))
os.symlink(os.path.dirname(REAL_ROOT), os.path.join(tmp, "link-to-home"))
refused = {
    "unset": (None, {}),
    "empty": ("", {}),
    "relative": ("config", {}),
    "the real root": (REAL_ROOT, {}),
    "the real root spelled with ..": (os.path.join(REAL_ROOT, "projects", ".."), {}),
    "inside it": (os.path.join(REAL_ROOT, "sandbox"), {}),
    "around it": (os.path.dirname(REAL_ROOT), {}),
    "the filesystem root": ("/", {}),
    "a link to it": (os.path.join(tmp, "link-to-real"), {}),
    "inside a link to it": (os.path.join(tmp, "link-to-real", "sandbox"), {}),
    "inside a link to its home": (os.path.join(tmp, "link-to-home", ".claude"), {}),
    "the real root with $HOME elsewhere": (REAL_ROOT, {"HOME": HOME_ELSEWHERE}),
}
REAL_HOME, FIRMLINK = os.path.dirname(REAL_ROOT), "/System/Volumes/Data"
if os.path.isdir(FIRMLINK + REAL_HOME):
    refused |= {"the real root through the data volume's firmlink": (FIRMLINK + REAL_ROOT, {}),
                "its home through the firmlink": (FIRMLINK + REAL_HOME, {}),
                "inside it through the firmlink": (FIRMLINK + REAL_ROOT + "/sandbox", {})}
if os.path.exists(REAL_HOME.upper()) and os.path.samefile(REAL_HOME, REAL_HOME.upper()):
    refused |= {"the real root in another case": (os.path.join(REAL_HOME, ".CLAUDE"), {}),
                "its whole path upper-cased": (REAL_ROOT.upper(), {}),
                "inside it in another case": (os.path.join(REAL_HOME, ".Claude", "projects"), {}),
                "inside it in another case, not made yet": (os.path.join(REAL_HOME, ".Claude", "not-yet", "x"), {})}
for what, (config, extra) in refused.items():
    scenario = f"refusal: {what}"
    # The rule first, alone: a stand-in that accepted one of these would make its FIFOs in the real root.
    if not check(not fake.is_sandbox(config), "is_sandbox refuses it"):
        continue
    for print_mode in (True, False):
        # stdin stays open and silent: a stand-in that read it before refusing would hang here.
        f = Fake("--session-id", str(uuid.uuid4()), env=fake_env(config, **extra), print_mode=print_mode)
        code = f.exited(timeout=5)
        out, err = f.p.stdout.read(), f.p.stderr.read()
        f.p.stdin.close()
        check(code == 2 and err == REFUSAL and out == "",
              f"{'-p' if print_mode else 'terminal'}: exits 2 before reading stdin, saying why: {code} {err!r} {out[:80]!r}")

scenario = "refusal: $HOME elsewhere, its .claude a sandbox"
elsewhere = os.path.join(HOME_ELSEWHERE, ".claude")
sid = str(uuid.uuid4())
f = Fake("--session-id", sid, env=fake_env(elsewhere, HOME=HOME_ELSEWHERE))
init(f)
f.prompt("hello from elsewhere", sid)
f.idle()
code, _, err = f.close()
check(code == 0, f"runs: {code} {err!r}")
check(any(n == sid + ".jsonl" for _, _, ns in os.walk(os.path.join(elsewhere, "projects")) for n in ns),
      "writes its session under the sandbox")

scenario = "refusal: a link to a sandbox"
os.symlink(CONFIG, os.path.join(tmp, "link-to-config"))
for config in (CONFIG, os.path.join(tmp, "link-to-config"), os.path.join(tmp, "not-made-yet", "claude")):
    check(fake.is_sandbox(config), f"is_sandbox takes {config}")
f = Fake("--session-id", str(uuid.uuid4()), config=os.path.join(tmp, "link-to-config"))
init(f)
code, _, err = f.close()
check(code == 0, f"runs: {code} {err!r}")

for flag in ("--session-id", "--resume"):
    scenario = f"refusal: {flag} that is not a UUID"
    f = Fake(flag, "../../../escape-sid")
    try:
        f.send({"type": "control_request", "request_id": "i", "request": {"subtype": "initialize"}})
        f.prompt("hi", "../../../escape-sid")
    except BrokenPipeError:
        pass
    code, out, err = f.close()
    check(code == 2 and "UUID" in err and out == [], f"exits 2 saying why: {code} {err!r}")
    check(not [n for n in os.listdir(tmp) if n.startswith("escape-sid")], "writes nothing outside the sandbox")


# --- holds ---
HOLD = os.path.join(checkout, "scripts", "hold")
CLEANUP = os.path.join(checkout, "scripts", "sandbox-cleanup")
CTL = os.path.join(CONFIG, "fake-claude")


def hold(*args, sid=None, env_sandbox=False, timeout=15):
    """scripts/hold on CONFIG: (exit code, stdout, stderr)."""
    where = [] if env_sandbox else ["--sandbox", CONFIG]
    env = fake_env(None, **({"PROOF_SANDBOX": CONFIG} if env_sandbox else {}))
    r = subprocess.run([HOLD, *where, *args, *(["--session", sid] if sid else [])], env=env, capture_output=True,
                       text=True, timeout=timeout)
    return r.returncode, r.stdout.strip(), r.stderr.strip()


def hold_bg(*args, sid=None):
    return subprocess.Popen([HOLD, "--sandbox", CONFIG, *args, *(["--session", sid] if sid else [])],
                            env=fake_env(None), stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)


def waiting(w):
    """Blocks until a background `hold wait` says it is waiting on a live stand-in, so what follows goes through the
    notify FIFO, not its first read of .at."""
    line = w.stderr.readline() if select.select([w.stderr], [], [], 10)[0] else "(nothing for 10 s)"
    check("waiting for" in line, f"the waiter says it waits: {line!r}")


def bg_code(p, timeout=10):
    try:
        return p.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        p.kill()
        p.wait()
        return "still waiting"


def since_started(lines):
    """The turn's own lines: from its `command_lifecycle started` on."""
    i = next((i for i, l in enumerate(lines) if sig(l) == "command_lifecycle:started"), None)
    return [] if i is None else lines[i:]


def held_at(f, sid, name):
    """Waits for the hold and returns every stdout line so far."""
    code, _, err = hold("wait", name, "--timeout", "10", sid=sid)
    check(code == 0, f"hold wait {name} returns 0: {code} {err}")
    check(hold("at", sid=sid)[:2] == (0, name), f"hold at names {name}: {hold('at', sid=sid)}")
    return f.drain()


def text_of(lines, kind="text_delta"):
    return "".join(l["event"]["delta"].get("text", "") for l in lines
                   if sig(l) == f"stream_event:content_block_delta:{kind}")


scenario = "hold: text"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
check(hold("wait", "text", "--timeout", "0.3", sid=sid)[0] == 1, "hold wait times out with 1 while nothing is held")
check(hold("at", sid=sid)[:2] == (0, ""), "hold at is empty while nothing is held")
p = f.prompt("hello hold=text", sid)
seen = held_at(f, sid, "text")
reply = "Echo: hello hold=text"
check(sig(seen[-1]) == "stream_event:content_block_delta:text_delta" and 0 < len(text_of(seen)) < len(reply),
      f"held mid-sentence, after the first text delta: {[sig(l) for l in seen[-2:]]} {text_of(seen)!r}")
check(not any(l.get("type") == "assistant" and l["message"]["content"][0]["type"] == "text" for l in seen),
      "the text block is not settled while held")
check(hold("release", "thinking", sid=sid)[0] == 1, "releasing a hold the stand-in is not at exits 1")
check(f.drain() == [], "still held after a release of another name")
check(hold("release", "text", sid=sid)[0] == 0, "releasing the hold it is at exits 0")
rest = f.idle()
check(text_of(seen + rest) == reply and next(l for l in rest if l.get("type") == "result")["result"] == reply,
      "the reply runs on to its end once released")
check(hold("at", sid=sid)[:2] == (0, ""), "hold at is empty again")
check(hold("release", "text", sid=sid)[0] == 1, "a release with nothing held exits 1")
check(f.drain() == [], "nothing more said")
code, _, _ = f.close()
check(code == 0, "exit 0")
check(not os.path.exists(os.path.join(CTL, sid + ".hold")), "the hold FIFO is removed at exit")
check(open(os.path.join(CTL, sid + ".at")).read() == "", "the .at file is empty at exit")
check(hold("release", "text", "--early", sid=sid)[0] == 2, "a release with no stand-in exits 2, even --early")
check(hold("wait", "text", "--timeout", "0.3", sid=sid)[0] == 1, "a wait with no stand-in yet times out with 1")
check(hold("at", sid=sid)[0] == 2, "hold at with no stand-in exits 2")
check_file(sid, [p], f.seen, ["Prompt", "Reply", "Reply"], ["hello hold=text", reply])

scenario = "hold: thinking, waited on before it comes"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
w = hold_bg("wait", "thinking", "--timeout", "0", sid=sid)
waiting(w)
f.prompt("think hold=thinking", sid)
check(bg_code(w) == 0, "a wait begun before the hold returns when it comes")
seen = f.drain()
check(sig(seen[-1]) == "stream_event:content_block_delta:thinking_delta"
      and sum(sig(l) == "stream_event:content_block_delta:thinking_delta" for l in seen) == 1,
      f"held after the first thinking delta: {[sig(l) for l in seen[-2:]]}")
hold("release", "thinking", sid=sid)
f.idle()
f.close()

scenario = "hold: settle:2"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("settle hold=settle:2", sid)
seen = held_at(f, sid, "settle:2")
check(sig(seen[-1]) == "stream_event:content_block_stop:" and sum(sig(l) == "stream_event:content_block_stop:" for l in seen) == 2
      and not any(sig(l) == "stream_event:message_delta" for l in seen),
      f"held after the second block's stop, before the message ends: {[sig(l) for l in seen[-3:]]}")
check([l["message"]["content"][0]["type"] for l in file_lines(sid)[1:]] == ["thinking", "text"],
      "both blocks' lines are in the file")
hold("release", "settle:2", sid=sid)
f.idle()
f.close()

scenario = "hold: queued, with a prompt queued and an interrupt while held"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("wait hold=queued", sid)
seen = held_at(f, sid, "queued")
check(sig(seen[-1]) == "command_lifecycle:queued" and not any(sig(l) == "command_lifecycle:started" for l in seen),
      f"held after queued, before the turn starts: {[sig(l) for l in seen[-2:]]}")
check(hold("release", "queued", sid=sid)[0] == 0, "released")
f.idle()
p = f.prompt("hold the text hold=text", sid)
held_at(f, sid, "text")
q2 = f.prompt("behind the hold", sid)
queued = f.until(lambda l: l.get("type") == "command_lifecycle")
check(queued[-1]["state"] == "queued" and queued[-1]["command_uuid"] == q2, "a prompt sent while held is queued")
check(f.drain() == [] and hold("at", sid=sid)[1] == "text", "and the stand-in stays held")
f.send({"type": "control_request", "request_id": "int-h", "request": {"subtype": "interrupt"}})
tail = f.until(lambda l: sig(l) == "command_lifecycle:cancelled")
same_shape(tail, cut_tail, "an interrupt while held")
check(tail[0]["response"]["request_id"] == "int-h" and tail[0]["response"]["response"]["still_queued"] == [q2],
      "the interrupt is answered with the queued prompt")
check(hold("at", sid=sid)[:2] == (0, ""), "hold at is empty after the interrupt")
after = f.idle()
check(next(l for l in after if l.get("type") == "result")["result"] == "Echo: behind the hold", "the queued prompt runs")
f.close()

scenario = "reply table"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("reply table hold=table", sid)
text = text_of_deltas(held_at(f, sid, "table"), "text_delta")
check(text.endswith("| File | Lines |\n|---"), f"held between a table's header row and its delimiter row: {text[-40:]!r}")
hold("release", "table", sid=sid)
f.idle()
f.close()

# chat-states.sh's crashed-queued: held at the crash's first stream line, a prompt queued behind it.
scenario = "hold: crash at @5, with a prompt queued"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("crash now hold=@5", sid)
seen = held_at(f, sid, "@5")
check(any(sig(l) == "command_lifecycle:started" for l in seen) and any(l.get("isReplay") for l in seen)
      and not any(sig(l) == "stream_event:message_start" for l in seen),
      f"held after the prompt started and was replayed, before the crash's stream: {[sig(l) for l in seen]}")
q2 = f.prompt("queued before the crash", sid)
queued = f.until(lambda l: l.get("type") == "command_lifecycle")
check(queued[-1]["state"] == "queued" and queued[-1]["command_uuid"] == q2, "a prompt sent while held is queued")
check(hold("release", "@5", sid=sid)[0] == 0, "released")
code, _, err = f.close()
check(code == 1 and "crashed mid-turn" in err, f"exits 1 saying why: {code} {err!r}")
check(not any(l.get("command_uuid") == q2 and l.get("state") == "started" for l in f.seen), "the queued prompt never starts")
check_file(sid, [p], f.seen, ["Prompt"], ["crash now hold=@5"])

scenario = "hold: stdin EOF while held"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("bye hold=text", sid)
held_at(f, sid, "text")
code, _, err = f.close()
check(code == 0, f"exits 0: {code} {err}")
check(not os.path.exists(os.path.join(CTL, sid + ".hold")) and not os.path.exists(os.path.join(CTL, sid + ".notify")),
      "its FIFOs are removed")

scenario = "hold: a wait outlived by the stand-in"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
w = hold_bg("wait", "text", sid=sid)
waiting(w)
f.close()
check(bg_code(w) == 2 and "exited before text" in w.stderr.read(), "a wait whose stand-in exits returns 2, saying so")

scenario = "hold: a wait begun before the stand-in starts"
sid = str(uuid.uuid4())
w = hold_bg("wait", "text", "--timeout", "10", sid=sid)
f = Fake("--session-id", sid)
init(f)
f.prompt("late hold=text", sid)
check(bg_code(w) == 0, "waits for the stand-in to appear, then for its hold")
hold("release", "text", sid=sid)
f.idle()

scenario = "hold: a wait across a restart of the session's stand-in"
f.prompt("killed hold=text", sid)
held_at(f, sid, "text")
f.p.kill()
f.p.wait()
check(open(os.path.join(CTL, sid + ".at")).read() == "text", "a killed stand-in leaves its FIFOs and .at behind")
w = hold_bg("wait", "text", "--timeout", "10", sid=sid)
g = Fake("--resume", sid)
init(g)
waiting(w)
g.prompt("restarted hold=text", sid)
check(bg_code(w) == 0, "a dead predecessor's FIFO and .at are not yet a stand-in; the restarted one is")
hold("release", "text", sid=sid)
g.idle()
g.close()

scenario = "hold: a wait without --session for the one stand-in to come"
w = hold_bg("wait", "start", "--timeout", "10")
hold("set", "start")
f = Fake("--session-id", str(uuid.uuid4()))
check(bg_code(w) == 0, "finds the stand-in when it appears")
hold("release", "start", sid=f.p.args[f.p.args.index("--session-id") + 1])
init(f)
f.close()

scenario = "hold: unknown names"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
for verb in (["wait", "bogus", "--timeout", "1"], ["release", "bogus", "--early"], ["wait", "text:0", "--timeout", "1"],
             ["wait", "@0", "--timeout", "1"], ["wait", "fail-start", "--timeout", "1"], ["release", "start:x", "--early"]):
    check(hold(*verb, sid=sid)[0] == 2, f"hold {' '.join(verb)} exits 2")
check(hold("wait", "text", "--timeout", "1", sid="../escape")[0] == 2, "a --session that is not a UUID exits 2")
f.prompt("warn hold=bogus,text:2", sid)
f.idle()
code, _, err = f.close()
check("unknown hold bogus" in err and "unknown hold text:2" not in err, f"the stand-in warns of a name it does not know: {err!r}")

scenario = "hold: ask"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("ask me hold=ask", sid)
seen = held_at(f, sid, "ask")
req = next(l for l in seen if l.get("type") == "control_request")
check(sig(seen[-1]) == "rate_limit_event", f"held with the question pending: {[sig(l) for l in seen[-2:]]}")
q = req["request"]["input"]["questions"][0]
f.send({"type": "control_response", "response": {"subtype": "success", "request_id": req["request_id"], "response": {
    "behavior": "allow", "updatedInput": {**req["request"]["input"], "answers": {q["question"]: q["options"][0]["label"]}}}}})
rest = f.idle()
check("First option" in next(l for l in rest if l.get("type") == "result")["result"], "an answer ends the hold and the turn")
check(hold("at", sid=sid)[:2] == (0, ""), "hold at is empty after the answer")
f.close()

scenario = "hold: @N"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("count hold=@5", sid)
seen = since_started(held_at(f, sid, "@5"))
check(len(seen) == 4, f"held before the turn's 5th line: {[sig(l) for l in seen]}")
hold("release", "@5", sid=sid)
f.idle()
f.close()

scenario = "hold: @all, then all"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("step hold=@all", sid)
seen = []
for n in range(1, 6):
    seen += held_at(f, sid, f"@{n}")
    check(len(since_started(seen)) == n - 1, f"held before line {n}: {len(since_started(seen))} lines")
    check(hold("release", f"@{n}", sid=sid)[0] == 0, f"@{n} released")
check(hold("wait", "@6", "--timeout", "10", sid=sid)[0] == 0 and hold("release", "all", sid=sid)[0] == 0,
      "release all at @6")
rest = f.idle()
check(rest[-1]["state"] == "idle" and hold("at", sid=sid)[:2] == (0, ""), "release all lets the turn run to its end")
f.close()

scenario = "hold: early releases"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
check(hold("release", "text", sid=sid)[0] == 1, "a release of a hold not reached, without --early, exits 1")
w = hold_bg("wait", "text", "--timeout", "10", sid=sid)
waiting(w)
f.prompt("plain hold=text", sid)
check(bg_code(w) == 0, "the hold is reached")
held = f.drain()
check(not any(l.get("type") == "result" for l in held) and hold("at", sid=sid)[1] == "text",
      "and holds, since the refused release was not written")
hold("release", "text", sid=sid)
f.idle()
check(hold("release", "text", "--early", sid=sid)[0] == 0, "an early release exits 0")
f.prompt("again hold=text,settle:2", sid)
seen = held_at(f, sid, "settle:2")
check(text_of(seen) == "Echo: again hold=text,settle:2", "an early release, sent while idle, passes the next turn's hold")
hold("release", "settle:2", sid=sid)
f.idle()
f.prompt("at three hold=@3,settle:2", sid)
held_at(f, sid, "@3")
check(hold("release", "settle:2", "--early", sid=sid)[0] == 0 and hold("release", "@3", sid=sid)[0] == 0, "released")
rest = f.idle()
check(rest[-1]["state"] == "idle", "a release kept from earlier in the turn passes its hold")
f.prompt("stale hold=@3", sid)
held_at(f, sid, "@3")
hold("release", "text", "--early", sid=sid)
hold("release", "@3", sid=sid)
f.idle()
f.prompt("fresh hold=text", sid)
held_at(f, sid, "text")
check(f.drain() == [], "a release left over from an earlier turn does not pass a later turn's hold")
hold("release", "text", sid=sid)
f.idle()
f.prompt("ask me hold=@3", sid)
held_at(f, sid, "@3")
hold("release", "@3", sid=sid)
req = f.until(lambda l: l.get("type") == "control_request")[-1]
check(hold("release", "text", "--early", sid=sid)[0] == 0, "an early release while the turn waits, at no hold")
q = req["request"]["input"]["questions"][0]
f.send({"type": "control_response", "response": {"subtype": "success", "request_id": req["request_id"], "response": {
    "behavior": "allow", "updatedInput": {**req["request"]["input"], "answers": {q["question"]: q["options"][0]["label"]}}}}})
f.idle()
f.prompt("after the ask hold=text", sid)
held_at(f, sid, "text")
check(f.drain() == [], "a release that arrived in an earlier turn, never read there, does not pass a later hold")
hold("release", "text", sid=sid)
f.idle()
check(hold("release", "text", "--early", sid=sid)[0] == 0, "an early release while idle")
f.prompt("no holds here", sid)
f.idle()
f.prompt("then hold=text", sid)
held_at(f, sid, "text")
check(f.drain() == [], "an idle release belongs to the next turn only")
hold("release", "text", sid=sid)
f.idle()
f.close()

scenario = "hold: @N counts only the turn's own lines"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
# The ask scenario writes 20 lines of its own, then waits for the answer: @21 is its echo of the answer.
f.prompt("ask me hold=@21", sid)
req = f.until(lambda l: sig(l) == "rate_limit_event")
req = next(l for l in req if l.get("type") == "control_request")
f.send({"type": "control_request", "request_id": "ctx", "request": {"subtype": "get_context_usage"}})
check(hold("wait", "@21", "--timeout", "0.5", sid=sid)[0] == 1, "an answer to the host takes no number")
f.until(lambda l: l.get("type") == "control_response" and l["response"]["request_id"] == "ctx")
q = req["request"]["input"]["questions"][0]
f.send({"type": "control_response", "response": {"subtype": "success", "request_id": req["request_id"], "response": {
    "behavior": "allow", "updatedInput": {**req["request"]["input"], "answers": {q["question"]: q["options"][0]["label"]}}}}})
check(held_at(f, sid, "@21") == [], "held before the echo of the answer, the 21st of the turn's own lines")
hold("release", "@21", sid=sid)
rest = f.idle()
check(rest[0].get("type") == "control_response" and rest[0]["response"]["request_id"] == req["request_id"],
      f"the echo comes once released: {sig(rest[0])}")
f.close()

scenario = "hold: the session found, and the sandbox from PROOF_SANDBOX"
os.makedirs(CTL, exist_ok=True)
os.mkfifo(os.path.join(CTL, "00000000-dead-4000-8000-000000000000.hold"))
sid = str(uuid.uuid4())
with open(os.path.join(CTL, sid + ".at"), "w") as stale:
    stale.write("text")
f = Fake("--session-id", sid)
init(f)
check(hold("at", env_sandbox=True)[:2] == (0, ""), "the one running stand-in is found, its .at emptied at start")
f.prompt("found hold=text", sid)
check(hold("wait", "text", "--timeout", "10", env_sandbox=True)[0] == 0, "wait without --session")
g = Fake("--session-id", str(uuid.uuid4()))
init(g)
check(hold("at")[0] == 2, "with two stand-ins running, --session is needed")
g.close()
check(hold("release", "text", env_sandbox=True)[0] == 0, "release without --session")
f.idle()
f.close()
check(hold("release", "text", "--early", sid="00000000-dead-4000-8000-000000000000")[0] == 2,
      "a FIFO nobody reads (ENXIO) exits 2")

scenario = "hold: start, from the holds file"
check(hold("set", "start")[0] == 0, "hold set start")
check(open(os.path.join(CTL, "holds")).read().split() == ["start"], "writes the holds file")
t = Fake("--session-id", str(uuid.uuid4()), print_mode=False)
t.p.stdout.readline()
t.p.stdin.close()
t.p.wait(timeout=10)
check(os.path.exists(os.path.join(CTL, "holds")), "a Terminal-tab stand-in leaves the holds file")
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
f.send({"type": "control_request", "request_id": "init-s", "request": {"subtype": "initialize"}})
check(hold("wait", "start", "--timeout", "10", sid=sid)[0] == 0, "held at start")
check(not os.path.exists(os.path.join(CTL, "holds")), "the -p stand-in consumed the holds file")
check(f.drain() == [], "initialize is not answered while held at start")
hold("release", "start", sid=sid)
r = f.until(lambda l: l.get("type") == "control_response")[-1]
check(r["response"]["request_id"] == "init-s", "initialize is answered once released")
f.close()
g = Fake("--session-id", str(uuid.uuid4()))
init(g)
g.close()
hold("set", "start")
f = Fake("--session-id", str(uuid.uuid4()))
code, out, err = f.close()
check(code == 0, f"stdin EOF while held at start exits 0: {code} {err}")
check(hold("set", "bogus")[0] == 2, "hold set refuses a name it does not know")

scenario = "hold: fail-start"
hold("set", "fail-start")
f = Fake("--session-id", str(uuid.uuid4()))
code = f.exited()
err = f.p.stderr.read()
check(code == 1 and "fail-start" in err and f.p.stdout.read() == "", f"exits 1 before answering initialize: {code} {err!r}")
f.p.stdin.close()
check(not os.path.exists(os.path.join(CTL, "holds")), "fail-start is consumed")
g = Fake("--session-id", str(uuid.uuid4()))
init(g)
g.close()


# --- B's scenarios, each against the turn of its recording ---
def rec_turn(name, nth=0, prompt=None):
    """The recorded stdout of one prompt's turn: the nth prompt's, or the one whose text is `prompt`."""
    r = recording(name)
    if prompt is not None:
        cmd = next(l["uuid"] for l in recording(name, "stdin") if l.get("type") == "user" and l["message"]["content"] == prompt)
    else:
        cmd = [l["command_uuid"] for l in r if sig(l) == "command_lifecycle:queued"][nth]
    return turn_of(r, cmd)


def one_turn(text, answer=None):
    """A fresh session's one turn; `answer(request)` answers each control_request the turn sends."""
    sid = str(uuid.uuid4())
    f = Fake("--session-id", sid)
    init(f)
    p = f.prompt(text, sid)
    got = []
    while True:
        got += f.until(lambda l: l.get("type") == "control_request" or sig(l) == "system:session_state_changed:idle")
        if got[-1].get("type") != "control_request":
            return f, sid, p, got
        f.send(answer(got[-1]))


def allow(req, answers=None):
    inp = req["request"]["input"]
    if answers is not None:
        inp = {**inp, "answers": answers}
    return {"type": "control_response", "response": {"subtype": "success", "request_id": req["request_id"],
                                                     "response": {"behavior": "allow", "updatedInput": inp}}}


def first_options(req):
    return allow(req, {q["question"]: q["options"][0]["label"] for q in req["request"]["input"]["questions"]})


def results_of(lines):
    return [b for l in lines if l.get("type") == "user" and isinstance(l["message"]["content"], list)
            for b in l["message"]["content"] if b.get("type") == "tool_result"]


def result_lines(lines):
    return [l for l in lines if l.get("type") == "result"]


def tools_of(lines):
    return [b for l in lines if l.get("type") == "assistant" for b in l["message"]["content"] if b["type"] == "tool_use"]


scenario = "code"
f, sid, p, turn = one_turn("code please")
same_shape(turn, rec_turn("code.jsonl"), "a reply with a fenced code block")
reply = text_of(turn)
check(reply.count("```") == 2 and reply.startswith("```"), f"one fenced block: {reply!r}")
f.close()
check_file(sid, [p], f.seen, ["Prompt", "Reply"], ["code please"])

scenario = "md"
f, sid, p, turn = one_turn("md please")
same_shape(turn, rec_turn("md.jsonl"), "a markdown reply")
reply = text_of(turn)
check(re.search(r"^\|.*\|$", reply, re.M) and "](https://" in reply and re.search(r"^- ", reply, re.M),
      f"a table, a link and a list: {reply!r}")
f.close()

for tool, rec_name, classes in (("bash", "tool-bash.jsonl", ["Prompt", "Continues", "ToolResult", "Reply"]),
                                ("read", "tool-read.jsonl", ["Prompt", "Continues", "ToolResult", "Reply"]),
                                ("write", "tool-write.jsonl", ["Prompt", "Continues", "ToolResult", "Reply"]),
                                ("edit", "tool-edit.jsonl", ["Prompt", "Continues", "Continues", "ToolResult",
                                                            "Continues", "Continues", "ToolResult", "Reply"])):
    scenario = f"tool {tool}"
    f, sid, p, turn = one_turn(f"tool {tool}")
    same_shape(turn, rec_turn(rec_name), f"a {tool} call")
    used = tools_of(turn)
    check(used and used[-1]["name"] == tool.capitalize() and len(results_of(turn)) == len(used),
          f"{tool.capitalize()} is called and answered: {[u['name'] for u in used]}")
    f.close()
    check_file(sid, [p], f.seen, classes, [f"tool {tool}"])
    if tool == "edit":
        check(list(used[-1]["input"]) == ["replace_all", "file_path", "old_string", "new_string"]
              and used[-1]["input"]["replace_all"] is False, f"the settled Edit input adds replace_all: {used[-1]['input']}")

scenario = "tool write lines=300"
f, sid, p, turn = one_turn("tool write lines=300")
content = tools_of(turn)[0]["input"]["content"]
check(content.count("\n") == 300 and sum(sig(l) == "stream_event:content_block_delta:input_json_delta" for l in turn) > 40,
      f"300 lines, streamed in many bursts: {content.count(chr(10))}")
f.close()

scenario = "tools 3"
f, sid, p, turn = one_turn("tools 3")
same_shape(turn, rec_turn("tools-parallel.jsonl"), "three calls in one message")
check(len(tools_of(turn)) == 3 and len(results_of(turn)) == 3, "three calls, three results")
starts = [i for i, l in enumerate(turn) if sig(l) == "stream_event:content_block_start:tool_use"]
firsts = [i for i, l in enumerate(turn) if l.get("type") == "user" and results_of([l])]
check(starts[1] < firsts[0] < starts[2] < firsts[1], "each result arrives while the next call streams, as recorded")
f.close()

scenario = "agent"
f, sid, p, turn = one_turn("agent please")
same_shape(turn, rec_turn("subagent.jsonl"), "a subagent in the background")
done = next(i for i, l in enumerate(turn) if sig(l) == "command_lifecycle:completed")
check(not any(sig(l) == "system:session_state_changed:idle" for l in turn[:done + 1])
      and any(l.get("parent_tool_use_id") for l in turn[done:]), "the turn completes running, then the subagent's lines")
sub = [os.path.join(d, n) for d, _, ns in os.walk(os.path.join(CONFIG, "projects")) for n in ns
       if n.startswith("agent-") and os.path.basename(os.path.dirname(d)) == sid]
check(len(sub) == 1 and all(json.loads(l)["isSidechain"] for l in open(sub[0])), f"the subagent's own file: {sub}")
check(any("<task-notification>" in str(l["message"]["content"]) for l in file_lines(sid) if l["type"] == "user"),
      "the main file has the task notification")
check(ccm_read(CONFIG, sid).returncode == 0, "the session reader reads it")
f.close()

scenario = "bg"
r = recording("background.jsonl")
first = rec_turn("background.jsonl")
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("bg please", sid)
turn = f.idle()
same_shape(turn, first, "a turn that leaves a background task")
later = f.idle()
same_shape(later, r[r.index(first[-1]) + 1:], "the task's end and the turn it starts")
check(not any(l.get("type") == "command_lifecycle" for l in later), "the follow-up turn has no command_lifecycle")
f.close()

for word, rec_name, qs in (("ask", "question.jsonl", (1, 2)), ("ask one", "question.jsonl", (1, 1)),
                           ("ask long", "question.jsonl", (1, 2)), ("ask parts", "ask-parts.jsonl", (2, 2)),
                           ("ask multi", "ask-multi.jsonl", (1, 3)), ("ask preview", "requests-preview.jsonl", (1, 2))):
    scenario = word
    reqs = []
    f, sid, p, turn = one_turn(word, lambda req: (reqs.append(req), first_options(req) if word != "ask multi" else allow(
        req, {req["request"]["input"]["questions"][0]["question"]: "Apple, Cherry"}))[1])
    recorded = [l for l in rec_turn(rec_name) if l.get("type") != "control_response" or "behavior" in (l["response"].get("response") or {})]
    same_shape(turn, request_waits(recorded), "a question turn")
    questions = reqs[0]["request"]["input"]["questions"]
    check((len(questions), len(questions[0]["options"])) == qs, f"{qs[0]} question(s), {qs[1]} options: {questions}")
    result = results_of(turn)[0]["content"]
    want = ", ".join(f'"{q["question"]}"="{"Apple, Cherry" if word == "ask multi" else q["options"][0]["label"]}"' for q in questions)
    check(result == f"Your questions have been answered: {want}. You can now continue with these answers in mind.",
          f"the tool_result as recorded: {result!r}")
    if word == "ask multi":
        check(questions[0]["multiSelect"] is True and "Apple, Cherry" in next(l for l in turn if l.get("type") == "result")["result"],
              "multi-select, its answer joined")
    if word == "ask preview":
        recorded_q = next(l for l in recording(rec_name) if l.get("type") == "control_request")["request"]["input"]["questions"]
        check([o.get("preview") for o in questions[0]["options"]] == [o["preview"] for o in recorded_q[0]["options"]],
              "each option's preview as recorded")
    if word == "ask long":
        check(all(len(o["label"]) + len(o["description"]) > 120 for o in questions[0]["options"]), "long options")
    f.close()

for word, rec_name in (("perm bash", "perm-bash.jsonl"), ("perm edit", "perm-edit.jsonl")):
    scenario = word
    reqs = []
    f, sid, p, turn = one_turn(word, lambda req: (reqs.append(req), allow(req))[1])
    same_shape(turn, rec_turn(rec_name), "a permission request")
    check(reqs[0]["request"]["tool_name"] == word.split()[1].capitalize() and reqs[0]["request"].get("permission_suggestions")
          and not reqs[0]["request"].get("requires_user_interaction"), f"a {word.split()[1]} permission: {reqs[0]['request']}")
    check(results_of(turn)[-1].get("is_error") is not True, "allowed, the tool runs")
    f.close()
    scenario = f"{word}, denied"
    f, sid, p, turn = one_turn(word, lambda req: {"type": "control_response", "response": {
        "subtype": "success", "request_id": req["request_id"], "response": {"behavior": "deny", "message": "Not now."}}})
    check(results_of(turn)[-1].get("is_error") is True and "Not now." in results_of(turn)[-1]["content"],
          "denied, the tool_result is an error carrying the reason")
    check(result_lines(turn)[-1].get("result") == f"You declined the {word.split()[1].capitalize()} call: Not now.",
          "the reply echoes the deny's message")
    f.close()


def deny(req, message):
    return {"type": "control_response", "response": {"subtype": "success", "request_id": req["request_id"],
                                                     "response": {"behavior": "deny", "message": message}}}


guard_said = next(l for l in recording("requests-guard.jsonl", "stdin") if l.get("type") == "control_response")["response"]["response"]["message"]
for word, rec_name in (("guard", "requests-guard.jsonl"), ("guard agent", "requests-guard-agent.jsonl"), ("guard strict", None)):
    scenario = word
    reqs = []
    f, sid, p, turn = one_turn(word, lambda req: (reqs.append(req), deny(req, guard_said))[1])
    got = {k: v for k, v in reqs[0]["request"].items() if k != "tool_use_id"}
    recorded = next(l for l in recording(rec_name or "requests-guard.jsonl") if l.get("type") == "control_request")["request"]
    recorded = {k: v for k, v in recorded.items() if k != "tool_use_id"}
    if word == "guard":
        check(got == recorded, f"the can_use_tool as recorded, field for field\n  got      {got}\n  recorded {recorded}")
        same_shape(turn, rec_turn(rec_name), "a guarded call denied with the user's words")
    elif word == "guard agent":
        check(got.keys() == recorded.keys() and got["agent_id"] == recorded["agent_id"] and got["input"]["command"] == recorded["input"]["command"],
              f"a subagent's ask, its fields as recorded: {got}")
    else:
        check(got.get("default_to_no") is True and got.get("requires_user_interaction") is True and got.get("title")
              and got.get("suppress_always_allow_rule") is True, f"marked to start on Deny: {got}")
    check(results_of(turn)[-1].get("is_error") is True and results_of(turn)[-1]["content"].endswith(guard_said),
          "denied, the tool_result carries the user's words")
    check(result_lines(turn)[-1].get("result") == f"You declined the Bash call: {guard_said}", "the reply echoes them")
    f.close()
scenario = "guard, allowed"
f, sid, p, turn = one_turn("guard", allow)
check(results_of(turn)[-1].get("is_error") is not True and result_lines(turn)[-1].get("result") == "Done: the Bash call ran.",
      "allowed, the call runs and the reply says so")
f.close()

scenario = "two"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("two please", sid)
first = f.until(lambda l: sig(l) == "stream_event:message_stop")
asked = [l for l in first if l.get("type") == "control_request"]
check([r["request"]["tool_name"] for r in asked] == ["AskUserQuestion"] and len(tools_of(first)) == 2,
      "the question is asked; the Bash call streams on behind it, not yet asked")
f.send(first_options(asked[0]))
second = f.until(lambda l: l.get("type") == "control_request")
check(second[-1]["request"]["tool_name"] == "Bash" and len(results_of(second)) == 1,
      "after the answer and its result, the Bash permission")
f.send(allow(second[-1]))
rest = f.idle()
same_shape(first + second + rest, rec_turn("two-requests.jsonl"), "two calls, one request at a time")
f.close()

for word, rec_name in (("ask me", "interrupt-question.jsonl"), ("perm bash", "interrupt-permission.jsonl")):
    scenario = f"{word}: interrupted while the request waits"
    sid = str(uuid.uuid4())
    f = Fake("--session-id", sid)
    init(f)
    f.prompt(word, sid)
    waiting = f.until(lambda l: sig(l) == "stream_event:message_stop")
    f.send({"type": "control_request", "request_id": "int-q", "request": {"subtype": "interrupt"}})
    tail = f.idle()
    recorded = rec_turn(rec_name)
    same_shape(waiting + tail, recorded, "a request interrupted")
    res = next(l for l in tail if l.get("type") == "result")
    check(results_of(tail)[0].get("is_error") is True and results_of(tail)[0]["content"].startswith("The user doesn't want")
          and res.get("terminal_reason") == "aborted_tools" and "result" not in res,
          "the call is refused, the turn aborted_tools with no text")
    f.close()

scenario = "a prompt queued while a call runs"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("tool bash hold=running", sid)
held_at(f, sid, "running")
q1, q2 = f.prompt("first queued", sid), f.prompt("second queued", sid)
f.send({"type": "control_request", "request_id": "cancel-q2", "request": {"subtype": "cancel_async_message", "message_uuid": q2}})
mid = f.until(lambda l: l.get("type") == "control_response")
check([(l["state"], l["command_uuid"]) for l in mid if l.get("type") == "command_lifecycle"]
      == [("queued", q1), ("queued", q2), ("cancelled", q2)] and mid[-1]["response"]["response"] == {"cancelled": True, "message_uuid": q2},
      "both queue while the call runs; the second is cancelled")
hold("release", "running", sid=sid)
rest = f.idle()
rec = recording("interrupt-queue-model.jsonl")
run = next(l["uuid"] for l in recording("interrupt-queue-model.jsonl", "stdin") if "sleep 6" in str(l.get("message")))
recorded = turn_of(rec, run)
after = lambda lines: [sig(l) for l in lines[next(i for i, l in enumerate(lines) if results_of([l])):]
                       if l.get("type") not in ("stream_event", "assistant") and sig(l) not in NOISE]
check(after(rest) == after(recorded), f"merged into the running turn, as recorded:\n  got      {after(rest)}\n  recorded {after(recorded)}")
check([(l["state"], l["command_uuid"]) for l in rest if l.get("type") == "command_lifecycle"]
      == [("started", q1), ("completed", q1), ("completed", p)] and sum(l.get("type") == "result" for l in rest) == 1,
      "one result covers both prompts")
check(any(l.get("type") == "attachment" and l["attachment"]["type"] == "queued_command" and l["attachment"]["source_uuid"] == q1
          for l in file_lines(sid)), "the file has the queued_command attachment")
f.close()

scenario = "retry"
f, sid, p, turn = one_turn("retry please")
same_shape(turn, rec_turn("api-retry.jsonl"), "a retried request")
r = next(l for l in turn if sig(l) == "system:api_retry")
check((r["attempt"], r["max_retries"], r["error_status"]) == (1, 10, 529), f"attempt 1 of 10: {r}")
check(r["retry_delay_ms"] == 593, f"the recorded delay by default: {r}")
check(any(l["type"] == "system" and l.get("subtype") == "api_error" for l in file_lines(sid)), "the file has the api_error line")
f.close()
f, sid, p, turn = one_turn("retry delay=3000 please")
r = next(l for l in turn if sig(l) == "system:api_retry")
check(r["retry_delay_ms"] == 3000, f"delay=N sets the delay: {r}")
check([l["retryInMs"] for l in file_lines(sid) if l.get("subtype") == "api_error"] == [3000], "and the file's api_error says it")
f.close()

scenario = "usage"
f, sid, p, turn = one_turn("usage please")
same_shape(turn, rec_turn("usage-warning.jsonl"), "a reply with a usage warning")
check(next(l for l in turn if l.get("type") == "rate_limit_event")["rate_limit_info"]["status"] == "allowed_warning",
      "the rate_limit_event warns")
f.close()

scenario = "compact"
f, sid, p, turn = one_turn("compact")
recorded = rec_turn("local-commands.jsonl", prompt="/compact")
# The recorded turn repeats the previous local command's synthetic reply after the summary; the stand-in has none.
recorded = [l for l in recorded if not (l.get("type") == "assistant" and l["message"]["model"] == "<synthetic>")]
same_shape(turn, recorded, "a compaction")
check([l.get("status") for l in turn if sig(l) == "system:status"][:2] == ["compacting", None], "compacting, then done")
lines = file_lines(sid)
check(any(l.get("subtype") == "compact_boundary" for l in lines) and any(l.get("isCompactSummary") for l in lines),
      "the file has the boundary and the summary")
check(ccm_read(CONFIG, sid).returncode == 0, "the session reader reads it")
f.close()


# --- control requests, each against its answer in control.jsonl ---
scenario = "control"
control_asked = {l["request_id"]: l["request"] for l in recording("control.jsonl", "stdin") if l.get("type") == "control_request"}
recorded_answer = {}
for l in recording("control.jsonl"):
    if l.get("type") == "control_response":
        r = l["response"]
        recorded_answer.setdefault((control_asked.get(r["request_id"], {}).get("subtype"), r["subtype"]), r)
ALLOWED = {"get_usage": {}, "get_context_usage": {}, "get_session_cost": {}, "get_settings": {}, "list_models": {},
           "mcp_status": {}, "file_suggestions": {"query": ""}, "set_model": {"model": "sonnet"},
           "apply_flag_settings": {"settings": {"effortLevel": "low"}},
           "set_max_thinking_tokens": {"max_thinking_tokens": None}, "stop_task": {"task_id": "no-such-task"}}


def control(f, rid, subtype, **fields):
    f.send({"type": "control_request", "request_id": rid, "request": {"subtype": subtype, **ALLOWED.get(subtype, {}), **fields}})
    return f.until(lambda l: l.get("type") == "control_response" and l["response"]["request_id"] == rid)[-1]["response"]


def keys_of(r):
    body = r.get("response")
    return sorted(r), sorted(body) if isinstance(body, dict) else body


def answers_as_recorded(f, when):
    for subtype in ALLOWED:
        got, want = control(f, f"{when}-{subtype}", subtype), recorded_answer[(subtype, "success")]
        check(keys_of(got) == keys_of(want), f"{when}: {subtype} answers with the recorded keys: {keys_of(got)} against {keys_of(want)}")


sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
f.send({"type": "control_request", "request_id": "init-c", "request": {"subtype": "initialize"}})
init_answer = f.until(lambda l: l.get("type") == "control_response")[-1]["response"]["response"]
recorded_init = recorded_answer[("initialize", "success")]["response"]
check(set(init_answer) <= set(recorded_init), f"initialize says nothing the recording does not: {set(init_answer) - set(recorded_init)}")
check([m["value"] for m in init_answer["models"]] == ["default", "opus", "sonnet", "haiku", "claude-opus-4-6",
                                                         "claude-haiku-4-5-20251001"]
      and all(set(m) <= set(recorded_init["models"][0]) for m in init_answer["models"]), "six models, shaped as recorded")
check(init_answer["commands"] and init_answer["agents"] and init_answer["fast_mode_state"] == "off"
      and init_answer["fast_mode_disabled_reason"] == "sdk_opt_in_required", "commands, agents and fast mode")
answers_as_recorded(f, "idle")
for subtype, fields in (("no_such_thing", {}), ("background_tasks", {}), ("set_model", {"model": "no-such-model-xyz"})):
    got = control(f, f"refused-{subtype}", subtype, **fields)
    want = recorded_answer.get((subtype, "error")) or recorded_answer[("no_such_thing", "error")]
    check(got["subtype"] == "error" and set(got) == set(want) and got["error_code"] == want["error_code"],
          f"{subtype} is refused as recorded: {got}")
check(control(f, "refused-x", "no_such_thing")["error"] == "Unsupported control request subtype: no_such_thing",
      "an unknown subtype is refused in the real CLI's words")
check(control(f, "unknown-model", "set_model", model="no-such-model-xyz")["error"] == "Model 'no-such-model-xyz' not found",
      "an unknown model is refused in the real CLI's words")
set_to = control(f, "to-haiku", "set_model", model="haiku")["response"]["model"]
control(f, "effort", "apply_flag_settings", settings={"effortLevel": "high"})
check(control(f, "settings", "get_settings")["response"]["applied"] == {"model": "claude-haiku-5-5", "effort": "high",
                                                                       "ultracode": False, "ultracodeRequested": False,
                                                                       "ultracodeAvailable": True},
      "get_settings applies what the setters chose")
control(f, "ultracode-on", "apply_flag_settings", settings={"ultracode": True})
check(control(f, "settings-u", "get_settings")["response"]["applied"]["ultracode"] is True, "ultracode on, effort kept")
control(f, "effort-same", "apply_flag_settings", settings={"effortLevel": "high"})
check(control(f, "settings-u2", "get_settings")["response"]["applied"]["ultracode"] is True, "an unmoved effort keeps it")
control(f, "effort-low", "apply_flag_settings", settings={"effortLevel": "low"})
got = control(f, "settings-u3", "get_settings")["response"]["applied"]
check(got["ultracode"] is False and got["effort"] == "low", f"an effort that moves turns it off, as 2.1.336 does: {got}")
control(f, "effort-back", "apply_flag_settings", settings={"effortLevel": "high"})
u = str(uuid.uuid4())
f.send({"type": "user", "uuid": u, "session_id": sid, "parent_tool_use_id": None,
        "message": {"role": "user", "content": "hello"}, "origin": {"kind": "human"}})
turn = f.idle()
models = {l["model"] for l in turn if sig(l) == "system:init"} | {l["message"]["model"] for l in turn if l.get("type") == "assistant"}
models |= {l["event"]["message"]["model"] for l in turn if sig(l) == "stream_event:message_start"}
check(set_to == "claude-haiku-5-5" and models == {set_to}, f"the next turn is on the model set: {models}")
replay = next(l for l in turn if l.get("type") == "user" and l.get("isReplay"))
check(replay.get("origin") == {"kind": "human"}, "the prompt's replay echoes its origin")
check(next(l for l in file_lines(sid) if l["uuid"] == u).get("origin") == {"kind": "human"}, "and its file line keeps it")
p2 = f.prompt("hello again", sid)
f.idle()
check("origin" not in next(l for l in file_lines(sid) if l["uuid"] == p2), "a prompt sent without origin has none")

scenario = "control: while held"
f.prompt("tool bash hold=running", sid)
held_at(f, sid, "running")
check(keys_of(control(f, "held-settings", "get_settings")) == keys_of(recorded_answer[("get_settings", "success")]),
      "a request read inside a named hold is answered as recorded")
check(control(f, "held-refused", "no_such_thing")["error_code"] == "unsupported_request", "and refused there too")
hold("release", "running", sid=sid)
f.idle()

scenario = "control: mid-turn"
f.prompt("hold on", sid)
f.until(lambda l: sig(l) == "stream_event:content_block_delta:text_delta")
answers_as_recorded(f, "mid-turn")
check(control(f, "mid-refused", "no_such_thing")["error_code"] == "unsupported_request", "refused mid-turn too")
f.send({"type": "control_request", "request_id": "int-c", "request": {"subtype": "interrupt"}})
f.idle()
f.close()

# --- B's holds in the new scenarios ---
scenario = "hold: code"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("code hold=code", sid)
seen = held_at(f, sid, "code")
check(text_of(seen).count("```") == 1 and len(text_of(seen)) > len("```python\n"), f"held inside the fence: {text_of(seen)!r}")
hold("release", "code", sid=sid)
f.idle()

scenario = "hold: input, running, result"
f.prompt("tool bash hold=input,running,result", sid)
seen = held_at(f, sid, "input")
n = sum(sig(l) == "stream_event:content_block_delta:input_json_delta" for l in seen)
hold("release", "input", sid=sid)
seen += held_at(f, sid, "running")
total = sum(sig(l) == "stream_event:content_block_delta:input_json_delta" for l in seen)
check(total > 2 and n == total // 2, f"input: held after half the input deltas ({n} of {total})")
check(file_lines(sid)[-1]["message"]["content"][0]["type"] == "tool_use" and not results_of(seen),
      "running: the tool_use line is in the file, with no tool_result yet")
hold("release", "running", sid=sid)
seen += held_at(f, sid, "result")
check(seen[-1].get("type") == "user" and results_of(seen[-1:]) and sum(sig(l) == "stream_event:message_start" for l in seen) == 1,
      "result: after the tool_result, before the next message starts")
hold("release", "result", sid=sid)
f.idle()
f.close()


# --- the holds scripts/chat-states.sh reaches its states by: each where the registry expects it ---
for prompt, name, last in (("bg please hold=task", "task", "system:session_state_changed:idle"),
                           ("retry please hold=retry", "retry", "system:api_retry"),
                           ("compact hold=compact", "compact", "system:status"),
                           ("usage please hold=usage", "usage", "rate_limit_event"),
                           ("agent please hold=task", "task", "system:task_progress"),
                           ("tools 3 hold=result:3", "result:3", "user")):
    scenario = f"registry hold: {prompt}"
    sid = str(uuid.uuid4())
    f = Fake("--session-id", sid)
    init(f)
    f.prompt(prompt, sid)
    seen = held_at(f, sid, name)
    check(seen and sig(seen[-1]) == last, f"held after {last}: {[sig(l) for l in seen[-2:]]}")
    hold("release", "all", sid=sid)
    f.close()


# --- replay and pace ---
scenario = "replay"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("replay code", sid)
turn = f.idle()
code_rec = recording("code.jsonl")
played = code_rec[next(i for i, l in enumerate(code_rec) if sig(l) == "command_lifecycle:queued") + 1:]
check([sig(l) for l in turn[2:]] == [sig(l) for l in played], f"plays the recorded stdout:\n  {shape(turn)}\n  {shape(played)}")
check(all(l.get("session_id") in (sid, None) for l in turn), "every line carries this session's id")
check(turn[2]["command_uuid"] == p, "the recorded prompt's uuid becomes the host's")
lines = file_lines(sid)
ids = {l.get("uuid") for l in lines}
check([l["type"] for l in lines if l["type"] in ("user", "assistant")] == ["user", "assistant"]
      and next(l for l in lines if l["type"] == "user")["uuid"] == p
      and all(l["sessionId"] == sid for l in lines if "sessionId" in l)
      and all(l["parentUuid"] in ids for l in lines if l.get("parentUuid")),
      "writes the recorded session lines, remapped, each parent in the file")
f.prompt("and after", sid)
check(text_of(f.idle()) == "Echo: and after", "the session goes on as a scenario after the replay")
f.close()

scenario = "replay: unexpected stdin"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("replay question", sid)
f.until(lambda l: l.get("type") == "control_request")
f.send({"type": "control_request", "request_id": "x", "request": {"subtype": "interrupt"}})
code = f.exited()
err = f.p.stderr.read()
check(code == 3 and "replay" in err and "control_response" in err, f"exits 3 saying what it expected: {code} {err!r}")
f.p.stdin.close()

scenario = "pace"
PACE = os.path.join(checkout, "scripts", "pace")
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("replay code hold=@all", sid)
start = datetime.now(timezone.utc)
pacer = subprocess.Popen([PACE, "--sandbox", CONFIG, "--session", sid, "code"], env=fake_env(None),
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
turn = f.idle()
took = (datetime.now(timezone.utc) - start).total_seconds()
check(bg_code(pacer) == 0, f"pace exits 0: {pacer.stderr.read()}")
stamped = [(d["t"], json.loads(d["stdout"])) for d in map(json.loads, open(os.path.join(DATA, "code.jsonl"))) if "stdout" in d]
after_queued = stamped[next(i for i, (_, l) in enumerate(stamped) if sig(l) == "command_lifecycle:queued") + 1:]
span = (after_queued[-1][0] - after_queued[0][0]) / 1000
check(0.8 * span <= took, f"played at the recorded pace: {took:.2f} s for a {span:.2f} s recording")
f.close()


scenario = "replay: host input while held"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("replay question hold=@all", sid)
n, seen = 1, held_at(f, sid, "@1")
while not any(l.get("type") == "control_request" for l in seen):
    hold("release", f"@{n}", sid=sid)
    n += 1
    seen += held_at(f, sid, f"@{n}")
req = next(l for l in seen if l.get("type") == "control_request")
f.send(allow(req, {q["question"]: q["options"][0]["label"] for q in req["request"]["input"]["questions"]}))
check(hold("release", "all", sid=sid)[0] == 0, "release all")
rest = f.idle()
check(rest[-1]["state"] == "idle", "an answer sent while held reaches the replay's stdin point; the replay ends")
f.close()

scenario = "replay: paced, with stdin after the prompt"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("replay question hold=@all", sid)
pacer = subprocess.Popen([PACE, "--sandbox", CONFIG, "--session", sid, "question"], env=fake_env(None),
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
req = f.until(lambda l: l.get("type") == "control_request")[-1]
f.send(allow(req, {q["question"]: q["options"][0]["label"] for q in req["request"]["input"]["questions"]}))
rest = f.idle()
check(rest[-1]["state"] == "idle" and bg_code(pacer, timeout=30) == 0, f"pace waits out the host's answer: {pacer.stderr.read()}")
f.close()

scenario = "replay: the host's request ids and prompt uuids"
for name in ("interrupt-queued", "interrupt-queue-model"):
    sid = str(uuid.uuid4())
    f = Fake("--session-id", sid)
    init(f)
    f.prompt(f"replay {name}", sid)
    ours, prompts = [], {}
    for k, l in enumerate(recording(f"{name}.jsonl", "stdin")[2:]):
        if l.get("type") == "control_request":
            l["request_id"] = f"host-{k}"
            ours.append(l["request_id"])
        elif l.get("type") == "user":
            prompts[l["uuid"]] = l["uuid"] = str(uuid.uuid4())
        f.send(l)
    f.until(lambda l: l.get("type") == "control_response" and l["response"]["request_id"] == ours[-1])
    answered = [l["response"]["request_id"] for l in f.seen if l.get("type") == "control_response"][1:]
    check(answered == ours, f"{name}: every control_response answers the host's request id: {answered} vs {ours}")
    queued = [u for l in f.seen if l.get("type") == "control_response"
              for u in ((l["response"].get("response") or {}).get("still_queued") or [])]
    check(all(u in prompts.values() for u in queued), f"{name}: still_queued names the host's prompts: {queued}")
    f.close()

scenario = "replay: twice in one session"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
for _ in range(2):
    f.prompt("replay code", sid)
    f.idle()
f.close()
uuids = [l["uuid"] for l in file_lines(sid) if l.get("uuid")]
check(len(uuids) == len(set(uuids)), f"no uuid twice: {len(uuids) - len(set(uuids))} repeated")

for word, rec_name in (("perm bash", "perm-bash.jsonl"), ("perm edit", "perm-edit.jsonl")):
    scenario = f"{word}: the request as recorded"
    reqs = []
    f, sid, p, turn = one_turn(word, lambda req: (reqs.append(req), allow(req))[1])
    recorded = next(l for l in recording(rec_name) if l.get("type") == "control_request")["request"]
    want = json.loads(json.dumps(recorded).replace('"/work', json.dumps(os.path.realpath(CWD))[:-1])
                      .replace(recorded["tool_use_id"], reqs[0]["request"]["tool_use_id"]))
    check(json.dumps(reqs[0]["request"]) == json.dumps(want), f"the whole body:\n  got  {json.dumps(reqs[0]['request'])}\n"
                                                             f"  want {json.dumps(want)}")
    f.close()

scenario = "an interrupt while a call runs"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("tool bash hold=running", sid)
held_at(f, sid, "running")
f.send({"type": "control_request", "request_id": "int-r", "request": {"subtype": "interrupt"}})
tail = f.idle()
stopped = next(json.loads(d["stdout"]) for d in map(json.loads, open(os.path.join(DATA, "interrupt-queued.jsonl")))
               if "stdout" in d and "Correction to the text above" in d["stdout"])
check(results_of(tail)[0]["content"] == results_of([stopped])[0]["content"], "the call gets the recorded text")
f.close()

scenario = "task: a background task parked"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("bg please hold=task", sid)
held_at(f, sid, "task")
check(f.drain() == [] and sig(f.seen[-1]) == "system:session_state_changed:idle", "the turn ends idle with the task parked")
f.prompt("meanwhile", sid)
turn = f.idle()
check(text_of(turn) == "Echo: meanwhile" and hold("at", sid=sid)[1] == "task",
      "a prompt sent meanwhile runs at once; the task stays parked")
check(hold("release", "task", sid=sid)[0] == 0, "released")
later = f.idle()
check(any(sig(l) == "system:task_notification" for l in later) and later[-1]["state"] == "idle",
      "the task ends and its turn reports")
f.close()

scenario = "linger: twice in one session"
sid = str(uuid.uuid4())
p_ = subprocess.Popen([FAKE, "-p", "--session-id", sid], cwd=CWD, env=fake_env(CONFIG), stdin=subprocess.PIPE,
                      stdout=subprocess.PIPE, stderr=subprocess.PIPE, process_group=0)
idles = 0
for t in ("linger once", "linger twice"):
    p_.stdin.write((json.dumps({"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": t}}) + "\n").encode())
    p_.stdin.flush()
    for raw in p_.stdout:
        if json.loads(raw).get("subtype") == "session_state_changed" and json.loads(raw)["state"] == "idle":
            break
exits = [n for n in os.listdir(CTL) if n.startswith(sid) and n.endswith(".exit")]
check(len(exits) == 2, f"one exit FIFO per holder: {exits}")
zombies = [l for l in subprocess.run(["ps", "-ax", "-o", "ppid=,stat="], capture_output=True, text=True).stdout.splitlines()
           if l.split()[0] == str(p_.pid) and "Z" in l.split()[1]]
check(not zombies, f"no zombie left behind: {zombies}")
os.killpg(p_.pid, 9)
p_.wait()
check(hold("release", "exit", sid=sid)[0] == 0, "hold release exit")
check(p_.stdout.read() == b"" and p_.stderr.read() == b"", "both holders let go")


# --- linger ---
scenario = "linger"
sid = str(uuid.uuid4())
env = fake_env(CONFIG)
p_ = subprocess.Popen([FAKE, "-p", "--session-id", sid], cwd=CWD, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                      stderr=subprocess.PIPE, process_group=0)
for line in ({"type": "control_request", "request_id": "i", "request": {"subtype": "initialize"}},
             {"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": "linger please"}}):
    p_.stdin.write((json.dumps(line) + "\n").encode())
p_.stdin.flush()
for raw in p_.stdout:
    if json.loads(raw).get("subtype") == "session_state_changed" and json.loads(raw)["state"] == "idle":
        break
os.killpg(p_.pid, 9)
p_.wait()
check(not select.select([p_.stdout, p_.stderr], [], [], 0)[0], "after a group kill the pipes stay open")
check(hold("release", "exit", sid=sid)[0] == 0, "hold release exit")
check(p_.stdout.read() == b"" and p_.stderr.read() == b"", "the holder lets go of the pipes when released")
check(hold("release", "exit", sid=sid)[0] == 2, "a release with no holder exits 2")

scenario = "linger: the app exits"
sid = str(uuid.uuid4())
app = subprocess.Popen([sys.executable, "-I", "-c", """
import json, os, subprocess, sys
p = subprocess.Popen(sys.argv[1:], stdin=subprocess.PIPE, stdout=sys.stdout, stderr=sys.stdout, process_group=0)
p.stdin.write((json.dumps({"type": "user", "uuid": "%s", "message": {"role": "user", "content": "linger please"}}) + "\\n").encode())
p.stdin.close()
p.wait()
print("stand-in exited", flush=True)
sys.stdin.readline()
""" % uuid.uuid4(), FAKE, "-p", "--session-id", sid], cwd=CWD, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
for raw in app.stdout:
    if raw.startswith(b"stand-in exited"):
        break
check(not select.select([app.stdout], [], [], 0)[0], "the stand-in has exited and its holder keeps the pipe")
app.stdin.close()
app.wait()
check(app.stdout.read() == b"", "the holder lets go when the app's process exits")


# --- scripts/sandbox-cleanup ---
scenario = "sandbox-cleanup"
check(subprocess.run([CLEANUP, os.path.join(tmp, "nothing-here")], capture_output=True).returncode == 0,
      "a sandbox with no fake-claude dir is fine")
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
f.prompt("cleaned hold=text,settle:2", sid)
held_at(f, sid, "text")
holder = os.path.join(CTL, "11111111-0000-4000-8000-000000000000.exit")
os.mkfifo(holder)
fd = os.open(holder, os.O_RDWR | os.O_NONBLOCK)
hold("set", "start")
r = subprocess.run([CLEANUP, CONFIG], capture_output=True, text=True)
check(r.returncode == 0, f"exits 0 beside a stale FIFO (ENXIO): {r.returncode} {r.stderr}")
rest = f.idle()
check(rest[-1]["state"] == "idle", "every hold left in the turn is released")
check(os.read(fd, 100).split() == [b"exit"], "a lingering holder is released")
os.close(fd)
os.unlink(holder)
check(not os.path.exists(os.path.join(CTL, "holds")), "pending holds are dropped")
check(subprocess.run([CLEANUP, CONFIG], capture_output=True).returncode == 0, "run again, on an idle stand-in")
f.prompt("after cleanup hold=text", sid)
held_at(f, sid, "text")
check(f.drain() == [], "an idle stand-in is left alone: its next turn still holds")
hold("release", "text", sid=sid)
f.idle()
f.close()
check(subprocess.run([CLEANUP], capture_output=True).returncode == 2, "usage exits 2")


# --- the clock ---
CLOCK = "2026-11-01T09:00:00Z"
CLOCK_SID = "c10c0000-0000-4000-8000-000000000000"


def clocked(config, *args, clock=CLOCK, prompts=("first", "second")):
    f = Fake(*args, config=config, env=fake_env(config, **({"FAKE_CLAUDE_CLOCK": clock} if clock else {})))
    init(f)
    for t in prompts:
        f.prompt(t, CLOCK_SID)
        f.idle()
    f.close()
    path = next(os.path.join(d, n) for d, _, ns in os.walk(os.path.join(config, "projects")) for n in ns
                if n == CLOCK_SID + ".jsonl")
    return [json.loads(l) for l in open(path)], f.seen


def at(ts):
    return datetime.fromisoformat(ts.replace("Z", "+00:00"))


scenario = "clock"
a, a_out = clocked(os.path.join(tmp, "clock-a"), "--session-id", CLOCK_SID)
b, _ = clocked(os.path.join(tmp, "clock-b"), "--session-id", CLOCK_SID)
stamps = [l["timestamp"] for l in a]
check(stamps == [l["timestamp"] for l in b], "two runs write the same timestamps")
check(stamps[0] == "2026-11-01T09:00:00.250Z"
      and all(at(y) - at(x) == timedelta(milliseconds=250) for x, y in zip(stamps, stamps[1:])),
      f"250 ms per line from the clock: {stamps}")
by_uuid = {l["uuid"]: l["timestamp"] for l in a}
check(all(l["timestamp"] == by_uuid[l["uuid"]] for l in a_out if "timestamp" in l and l.get("uuid") in by_uuid),
      "a stdout line carries the timestamp of its file line")
c, _ = clocked(os.path.join(tmp, "clock-a"), "--resume", CLOCK_SID, clock="2026-10-01T00:00:00Z", prompts=("three",))
check(at(c[len(a)]["timestamp"]) == at(stamps[-1]) + timedelta(milliseconds=250), "a resume never goes back")
d, _ = clocked(os.path.join(tmp, "clock-a"), "--resume", CLOCK_SID, clock="2026-12-01T00:00:00Z", prompts=("four",))
check(d[len(c)]["timestamp"] == "2026-12-01T00:00:00.250Z", "a later clock is taken as given")
before = datetime.now(timezone.utc) - timedelta(seconds=1)
e, _ = clocked(os.path.join(tmp, "clock-wall"), "--session-id", CLOCK_SID, clock=None, prompts=("five",))
check(all(at(l["timestamp"]) >= before for l in e), "without the clock, the wall clock")
# A result's duration_ms spans its turn by the clock: from the line before the turn's first to its last.
results = [l for l in a_out if l.get("type") == "result"]
_, b_out = clocked(os.path.join(tmp, "clock-d"), "--session-id", CLOCK_SID)
check([r["duration_ms"] for r in results] == [r["duration_ms"] for r in b_out if r.get("type") == "result"],
      "two runs give the same durations")
second = next(i for i, l in enumerate(a) if l.get("type") == "user" and l["message"].get("content") == "second")
check(results[0]["duration_ms"] == 250 * second, f"250 ms per line of the turn: {results[0]['duration_ms']} for {second} lines")


# --- fixtures ---
def tree(root):
    out = {}
    for d, _, ns in os.walk(root):
        for n in ns:
            p = os.path.join(d, n)
            out[os.path.relpath(p, root)] = (open(p, "rb").read(), os.stat(p).st_mtime)
    return out


def fixture(script, *args):
    root = os.path.join(tmp, "fx", "claude")
    runs = []
    for _ in range(2):
        shutil.rmtree(os.path.join(tmp, "fx"), ignore_errors=True)
        os.makedirs(root)
        r = subprocess.run([os.path.join(checkout, "scripts", script), root, *args], capture_output=True, text=True)
        check(r.returncode == 0, f"runs: {r.stderr}")
        runs.append((r.stdout, tree(root)))
    check(runs[0] == runs[1], "two runs write the same bytes, times and ids")
    return root, runs[0][0]


def is_prompt(l):
    c = l["message"]["content"] if l["type"] == "user" else None
    return isinstance(c, str) or (isinstance(c, list) and not any(b["type"] == "tool_result" for b in c))


def png_ok(data):
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        return False
    i, idat, w, h = 8, b"", 0, 0
    while i < len(data):
        n, kind = struct.unpack(">I4s", data[i:i + 8])
        body = data[i + 8:i + 8 + n]
        if struct.unpack(">I", data[i + 8 + n:i + 12 + n])[0] != zlib.crc32(kind + body):
            return False
        if kind == b"IHDR":
            w, h = struct.unpack(">II", body[:8])
        if kind == b"IDAT":
            idat += body
        i += 12 + n
    return w > 0 and len(zlib.decompress(idat)) == h * (1 + 3 * w)


scenario = "chat-states-fixture"
root, printed = fixture("chat-states-fixture.sh")
sessions = dict(l.split() for l in printed.splitlines())
check({"history", "starting", "thinking", "text-mid-sentence", "stopped-mid-text", "failed-turn"} <= set(sessions),
      f"a session per state: {sorted(sessions)}")
for state, s in sessions.items():
    lines = file_lines_in(root, s)
    # reopened-real is a real file, whose bookkeeping lines carry no cwd.
    placed = [l for l in lines if "cwd" in l]
    check(placed and all(l["cwd"].startswith(os.path.join(root, "work")) and os.path.isdir(l["cwd"]) for l in placed),
          f"{state}: its cwd is under DIR/work")
    shown = ccm_read(root, s)
    check(shown.returncode == 0, f"{state}: the session reader reads it: {shown.stderr.strip()}")

for script in ("chat-states-fixture.sh", "long-fixture.sh"):
    for bad in ("relative-dir", "/"):
        scenario = f"{script}: refuses {bad}"
        r = subprocess.run([os.path.join(checkout, "scripts", script), bad], cwd=tmp, capture_output=True, text=True)
        check(r.returncode == 2 and "sandbox" in r.stderr, f"exits 2 saying why: {r.returncode} {r.stderr!r}")
        check(bad == "/" or not os.path.exists(os.path.join(tmp, bad)), "writes nothing")

scenario = "long-fixture"
root, printed = fixture("long-fixture.sh", "--turns", "40")
s = printed.strip()
lines = file_lines_in(root, s)
check(sum(map(is_prompt, lines)) == 40, "--turns 40 turns")
tools = {b["name"] for l in lines if l["type"] == "assistant" for b in l["message"]["content"] if b["type"] == "tool_use"}
check({"Bash", "Read", "Edit", "Write"} <= tools, f"Bash, Read, Edit and Write calls: {tools}")
blocks = [b for l in lines for b in (l["message"]["content"] if isinstance(l["message"]["content"], list) else [])]
texts = [b.get("text", "") for b in blocks if b["type"] == "text"]
check(any(b["type"] == "thinking" for b in blocks), "thinking")
check(any("```" in t for t in texts), "fenced code")
check(any(re.search(r"^(\|[^|\n]*){12}\|$", t, re.M) for t in texts), "a 12-column table")
check(any(re.search(r"\S{2000}", t) for t in texts), "a line with no break")
results = [b for b in blocks if b["type"] == "tool_result"]
check(any(isinstance(b["content"], str) and b["content"].count("\n") >= 1999 for b in results), "a 2,000-line tool result")
images = [b for l in lines if l["type"] == "user" and isinstance(l["message"]["content"], list)
          for b in l["message"]["content"] if b["type"] == "image"]
result_images = [c for b in results if isinstance(b["content"], list) for c in b["content"] if c["type"] == "image"]
check(images and result_images, "a pasted image and a tool-result image")
check(all(png_ok(base64.b64decode(i["source"]["data"])) for i in images + result_images), "the images are real PNGs")
shown = ccm_read(root, s)
check(shown.returncode == 0, f"the session reader reads it: {shown.stderr.strip()}")
root, printed = fixture("long-fixture.sh")
check(sum(map(is_prompt, file_lines_in(root, printed.strip()))) == 2000, "2,000 turns by default")

# --- the queue: each answer against the queue-*.jsonl recording that shows it ---
def answers(rec):
    return [l["response"]["response"] for l in recording(rec) if l.get("type") == "control_response"
            and isinstance(l["response"].get("response"), dict) and "still_queued" in l["response"]["response"]]


def interrupt(f, rid, **req):
    f.send({"type": "control_request", "request_id": rid, "request": {"subtype": "interrupt", **req}})
    return f.until(lambda l: l.get("type") == "control_response" and l["response"]["request_id"] == rid)


def answer_of(lines):
    return lines[-1]["response"]["response"]


def lifecycles(lines):
    return [(l["command_uuid"], l["state"]) for l in lines if l.get("type") == "command_lifecycle"]


def flagged_prompt(f, text, sid):
    u = str(uuid.uuid4())
    f.send({"type": "user", "uuid": u, "session_id": sid, "parent_tool_use_id": None,
            "message": {"role": "user", "content": text}, "requeue_if_interrupted_within_ms": 10000})
    return u


stop_answers, named_answers, now_answers, fold_answers, requeue_answers = (
    answers(r) for r in ("queue-stop.jsonl", "queue-named-stop.jsonl", "queue-send-now-all.jsonl", "queue-fold.jsonl",
                         "queue-requeue.jsonl"))

scenario = "queue: a Stop naming a queued prompt is spared, one naming the turn stops it, none running is idle"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("hold the line", sid)
first = f.until(lambda l: sig(l) == "stream_event:content_block_delta:text_delta")
start = next(l for l in first if sig(l) == "stream_event:message_start")
check(start.get("user_message_uuids") == [p], f"a prompt's turn names it on its first message: {start.get('user_message_uuids')}")
q = f.prompt("after the hold", sid)
f.until(lambda l: l.get("command_uuid") == q)
spared = answer_of(interrupt(f, "n1", for_user_message_uuids=[q]))
check(spared == {"still_queued": [q], "turn": "spared"} and set(spared) == set(stop_answers[0]),
      f"spared, as queue-stop.jsonl answers: {spared}")
stopped = interrupt(f, "n2", for_user_message_uuids=[p])
check(answer_of(stopped) == {"still_queued": [q], "turn": "stopped"}, f"stopped: {answer_of(stopped)}")
after = f.idle()
check(lifecycles(after)[:2] == [(p, "cancelled"), (q, "started")], f"the queue runs next: {lifecycles(after)}")
idle = answer_of(interrupt(f, "n3", for_user_message_uuids=[q]))
check(idle == {"still_queued": [], "turn": "idle"} == requeue_answers[-1], f"idle, as queue-requeue.jsonl: {idle}")
check(answer_of(interrupt(f, "n4")) == {"still_queued": []}, "a bare interrupt with nothing running changes nothing")
f.close()

scenario = "queue: send-now stops the turn, and what is pending runs as one turn"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("hold the line", sid)
f.until(lambda l: sig(l) == "stream_event:content_block_delta:text_delta")
check(answer_of(interrupt(f, "s0", send_now=True)) == {"still_queued": [], "send_now": "nothing_waiting"},
      "nothing waiting: nothing stops")
b, c = f.prompt("now-b", sid), f.prompt("now-c", sid)
f.until(lambda l: l.get("command_uuid") == c)
now = answer_of(interrupt(f, "s1", send_now=True))
check(now == {"still_queued": [b, c], "send_now": "stopped"} and set(now) == set(now_answers[0]), f"stopped: {now}")
after = f.idle()
check(lifecycles(after) == [(p, "cancelled"), (b, "started"), (c, "started"), (b, "completed"), (c, "completed")],
      f"both start together and complete together, as queue-send-now-all.jsonl: {lifecycles(after)}")
start = next(l for l in after if sig(l) == "stream_event:message_start")
check(start.get("user_message_uuids") == [b, c], f"the merged turn names both: {start.get('user_message_uuids')}")
res = [l for l in after if l.get("type") == "result"][-1]
check(res["user_message_uuids"] == [b, c], f"its result names both: {res['user_message_uuids']}")
line = next(l for l in file_lines(sid) if l["uuid"] == c)
check(line["message"]["content"] == "now-b\nnow-c" and line.get("mergedSendUuids") == [b],
      f"one user line under the last uuid: {line['message']['content']!r} {line.get('mergedSendUuids')}")
check(not any(l["uuid"] == b for l in file_lines(sid)), "no line of its own for the first")
check(res["result"] == "Echo: now-b\nnow-c", f"one reply answers both: {res.get('result')!r}")
f.close()

scenario = "queue: send-now during a tool call moves it to the background"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("tool bash hold=running", sid)
held_at(f, sid, "running")
e = f.prompt("now-e", sid)
f.until(lambda l: l.get("command_uuid") == e)
delivering = interrupt(f, "s2", send_now=True)
check(answer_of(delivering) == {"still_queued": [e], "send_now": "delivering"} and now_answers[1]["send_now"] == "delivering",
      f"delivering, as queue-send-now-all.jsonl: {answer_of(delivering)}")
after = f.idle()
moved = next(l for l in after if l.get("type") == "user" and not l.get("isReplay"))
check("moved to the background" in moved["message"]["content"][0]["content"], "the call's result says it moved")
res = next(l for l in after if l.get("type") == "result")
check((res["subtype"], res["is_error"], res.get("terminal_reason")) == ("success", False, "aborted_tools"),
      f"the turn ends success aborted_tools: {res['subtype']} {res.get('terminal_reason')}")
check(lifecycles(after)[:2] == [(p, "cancelled"), (e, "started")], f"the message runs next: {lifecycles(after)}")
f.close()

scenario = "queue: cancel_queued cancels what is pending as it stops"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("hold the line", sid)
f.until(lambda l: sig(l) == "stream_event:content_block_delta:text_delta")
b, c = f.prompt("b", sid), f.prompt("c", sid)
f.until(lambda l: l.get("command_uuid") == c)
got = interrupt(f, "c1", cancel_queued=True)
check(lifecycles(got) == [(b, "cancelled"), (c, "cancelled")], f"each cancelled first: {lifecycles(got)}")
check(answer_of(got) == {"still_queued": [], "cancelled": [b, c]} and set(answer_of(got)) == set(stop_answers[1]),
      f"listed under cancelled, as queue-stop.jsonl: {answer_of(got)}")
after = f.idle()
check(lifecycles(after) == [(p, "cancelled")], f"nothing else runs: {lifecycles(after)}")
f.close()

scenario = "queue: a flagged prompt a tool's end took in, then a Stop, goes back and runs next"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("tool bash hold=running,result", sid)
held_at(f, sid, "running")
fl = flagged_prompt(f, "put back", sid)
f.until(lambda l: l.get("command_uuid") == fl)
hold("release", "running", sid=sid)
held = held_at(f, sid, "result")
check((fl, "started") in lifecycles(held), "taken in at the tool's end")
got = interrupt(f, "f2", for_user_message_uuids=[p, fl])
check(lifecycles(got) == [(fl, "queued")], f"a second queued: {lifecycles(got)}")
check(answer_of(got) == {"still_queued": [fl], "put_back": [fl], "turn": "stopped"} and set(answer_of(got)) == set(fold_answers[1]),
      f"put back, as queue-fold.jsonl: {answer_of(got)}")
after = f.idle()
res = next(l for l in after if l.get("type") == "result")
check(res["user_message_uuids"] == [p], f"the stopped turn's result leaves it out: {res['user_message_uuids']}")
check(lifecycles(after)[:2] == [(p, "cancelled"), (fl, "started")], f"its own turn next: {lifecycles(after)}")
check(not any(l.get("attachment", {}).get("type") == "queued_command" for l in file_lines(sid)), "no queued_command line")
f.close()

scenario = "queue: an unflagged prompt a tool's end took in stays in the stopped turn"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("tool bash hold=running,result", sid)
held_at(f, sid, "running")
u = f.prompt("folded", sid)
f.until(lambda l: l.get("command_uuid") == u)
hold("release", "running", sid=sid)
held_at(f, sid, "result")
got = interrupt(f, "f1", for_user_message_uuids=[p, u])
check(answer_of(got) == {"still_queued": [], "turn": "stopped"} == fold_answers[0], f"stopped, as queue-fold.jsonl: {answer_of(got)}")
after = f.idle()
check(lifecycles(after) == [(u, "cancelled"), (p, "cancelled")], f"both cancelled and nothing runs after: {lifecycles(after)}")
res = next(l for l in after if l.get("type") == "result")
check(res["user_message_uuids"] == [p, u], f"its result names both: {res['user_message_uuids']}")
check(any(l.get("attachment", {}).get("source_uuid") == u for l in file_lines(sid)), "its queued_command line stays")
f.close()

scenario = "queue: a turn's later messages and a follow-up Claude starts itself name no prompt; Stop ends the follow-up"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("reply please", sid)
turn = f.idle()
starts = [l.get("user_message_uuids") for l in turn if sig(l) == "stream_event:message_start"]
check(starts[0] == [p] and all(s is None for s in starts[1:]) and len(starts) > 1, f"only the first names it: {starts}")
p = f.prompt("bg please hold=task,followup", sid)
held_at(f, sid, "task")
hold("release", "task", sid=sid)
held = held_at(f, sid, "followup")
starts = [l for l in held if sig(l) == "stream_event:message_start"]
check(starts and "user_message_uuids" not in starts[-1], "the follow-up names none")
check(answer_of(interrupt(f, "b1", for_user_message_uuids=[p])) == {"still_queued": [], "turn": "spared"},
      "a Stop naming the ended turn spares it")
got = interrupt(f, "b2")
after = f.idle()
res = next(l for l in after if l.get("type") == "result")
check(res["is_error"] and not lifecycles(after), f"a bare one stops it, with no lifecycle: {shape(after)}")
check(any(l.get("type") == "user" and l["message"]["content"][0].get("text") == fake.INTERRUPT_MARK for l in after),
      "with the marker")
f.close()

scenario = "queue: after a failed turn what is pending starts at once"
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("fail please hold=queued", sid)
held_at(f, sid, "queued")
q = f.prompt("after the failure", sid)
f.until(lambda l: l.get("command_uuid") == q)
hold("release", "queued", sid=sid)
after = f.idle()
check(lifecycles(after)[1:3] == [(p, "cancelled"), (q, "started")]
      and sum(sig(l) == "system:session_state_changed:idle" for l in after) == 1,
      f"no idle between, as queue-failed.jsonl: {lifecycles(after)}")
f.close()

# --- slash: the command list, a project command, and /config ---
scenario = "slash"
slash_rec = recording("slash-commands.jsonl")
listed = {c["name"]: c for c in next(l["response"]["response"]["commands"] for l in slash_rec
          if l.get("type") == "control_response" and "commands" in (l["response"].get("response") or {}))}
ours = {c["name"]: c for c in fake.COMMANDS}
for name in ("slash-cmd", "slash-skill", "config", "__remote-workflow", "usage", "context", "compact"):
    check(ours[name] == listed[name], f"/{name} as slash-commands.jsonl lists it: {ours[name]} vs {listed[name]}")
for name, suffix in (("chrome-browser", " (claude.ai sync)"), ("doctor", "")):
    trimmed = lambda c: {k: v for k, v in c.items() if k != "description"}
    check(trimmed(ours[name]) == trimmed(listed[name]) and ours[name]["description"].endswith(suffix),
          f"/{name} keeps the recorded shape, its description shortened: {ours[name]}")
check("plan usage" in ours["usage"]["description"], "/plan matches /usage only in its description")
sid = str(uuid.uuid4())
f = Fake("--session-id", sid)
init(f)
p = f.prompt("/slash-cmd hello", sid)
turn = f.idle()
rec_p = next(l["uuid"] for l in recording("slash-commands.jsonl", "stdin") if l.get("type") == "user")
same_shape(turn, turn_of(slash_rec, rec_p), "a project command's turn")
replay = next(l for l in turn if l.get("type") == "user")
rec_replay = next(l for l in slash_rec if l.get("type") == "user" and l.get("uuid") == rec_p)
# `origin` is the host's stamp, which this test's prompt does not carry.
check(sorted(replay) == sorted(k for k in rec_replay if k != "origin") and replay["uuid"] == p
      and replay["message"]["content"] == rec_replay["message"]["content"], f"the replay as recorded: {replay}")
check(text_of_deltas(turn, "text_delta") == "commanded hello", "the reply the recording's model gave")
lines = file_lines(sid)
at = next(i for i, l in enumerate(lines) if l.get("uuid") == p)
check("<command-name>/slash-cmd</command-name>" in lines[at]["message"]["content"] and lines[at + 1].get("isMeta")
      and lines[at + 1]["parentUuid"] == p, "the file's command line, the prompt's own, and the meta line under it")
p = f.prompt("/chrome-browser tabs", sid)
turn = f.idle()
lines = file_lines(sid)
at = next(i for i, l in enumerate(lines) if l.get("uuid") == p)
check("<command-name>/chrome-browser</command-name>" in lines[at]["message"]["content"] and lines[at + 1].get("isMeta")
      and text_of_deltas(turn, "text_delta") == "skilled tabs", "the synced skill, sent, is written as a skill's command line")
q = f.prompt("/config", sid)
turn = f.idle()
res = next(l for l in turn if l.get("type") == "result")
check(res["num_turns"] == 0 and res["result"] == fake.CONFIG_TEXT, "/config bare answers its usage as a local command")
synthetic = next(l for l in turn if l.get("type") == "assistant")
out_line = next(l for l in file_lines(sid) if l.get("uuid") == synthetic["uuid"])
check(out_line.get("subtype") == "local_command" and out_line["parentUuid"] == q,
      "the <synthetic> line's uuid is the file's output line, under the command's line, the prompt's")
f.close()

# --- model: start flags, the sandbox's settings, /model and /effort, set_model's lines, a missing model, the display ---
MS = recording("model-settings.jsonl")
MS_FILE = recording("model-settings.jsonl", "file")


def settings_of(f, rid):
    return control(f, rid, "get_settings")["response"]


def model_config(tag, settings=None):
    root = os.path.join(tmp, f"model-{tag}")
    os.makedirs(root, exist_ok=True)
    if settings is not None:
        with open(os.path.join(root, "settings.json"), "w") as out:
            out.write(settings if isinstance(settings, str) else json.dumps(settings))
    return root


scenario = "model: start flags"
cfg = model_config("flags")
sid = str(uuid.uuid4())
f = Fake("--session-id", sid, "--model", "claude-haiku-4-5-20251001", "--effort", "low", config=cfg)
init(f)
got = settings_of(f, "s1")
check(got["applied"]["model"] == "claude-haiku-4-5-20251001" and got["applied"]["effort"] is None,
      f"--model on a model without effort applies no effort: {got['applied']}")
check("model" not in got["effective"], "start flags leave effective as the files have it")
f.prompt("hello", sid)
turn = f.idle()
check({l["message"]["model"] for l in turn if l.get("type") == "assistant"} == {"claude-haiku-4-5-20251001"}, "answered on it")
reply = next(l for l in file_lines_in(cfg, sid) if l.get("type") == "assistant")
rec = next(l for l in MS_FILE if l.get("type") == "assistant" and l["message"]["model"].startswith("claude-haiku-4"))
check({k: reply.get(k) for k in ("effort", "perTurnEffort") if k in reply} == {k: rec.get(k) for k in ("effort", "perTurnEffort") if k in rec},
      f"a model without effort carries perTurnEffort null, as recorded: {reply.get('perTurnEffort')}")
f.close()
for argv, want in ((["--model", "default"], "claude-opus-5-5"), (["--model", "opusplan"], "claude-sonnet-5-5"),
                   (["--effort", "max"], "claude-opus-5-5")):
    sid = str(uuid.uuid4())
    f = Fake("--session-id", sid, *argv, config=cfg)
    init(f)
    a = settings_of(f, "s")["applied"]
    check(a["model"] == want and (argv[0] != "--effort" or a["effort"] == "max"), f"{argv} starts on {want}: {a}")
    f.close()
for argv, want in ((["--settings", '{"ultracode":true}'], True), ([], False)):
    sid = str(uuid.uuid4())
    f = Fake("--session-id", sid, *argv, config=cfg)
    init(f)
    check(settings_of(f, "s")["applied"]["ultracode"] is want, f"{argv}: ultracode {want}")
    f.close()

scenario = "model: the sandbox's settings"
cfg = model_config("file", {"model": "opus", "theme": "dark", "effortLevel": "low",
                            "modelSettings": {"claude-sonnet-5-5": {"effortLevel": "xhigh"}, "claude-opus-5-5": {"effortLevel": "max"}}})
sid = str(uuid.uuid4())
f = Fake("--session-id", sid, config=cfg)
init(f)
got = settings_of(f, "s1")
check(got["applied"]["model"] == "claude-opus-5-5" and got["applied"]["effort"] == "medium",
      f"the file's opus at its own effort: a saved max and a top-level effortLevel ignored: {got['applied']}")
check(got["effective"]["model"] == "opus" and got["effective"]["modelSettings"]["claude-sonnet-5-5"] == {"effortLevel": "xhigh"},
      f"effective carries the file's model and modelSettings: {got['effective']}")
check(control(f, "to-sonnet", "set_model", model="sonnet")["subtype"] == "success" and settings_of(f, "s2")["applied"]["effort"] == "xhigh",
      "set_model brings the model's saved effort")
control(f, "flag", "apply_flag_settings", settings={"effortLevel": "low"})
check(settings_of(f, "s3")["applied"]["effort"] == "low", "the effort flag overrides it")
control(f, "unflag", "apply_flag_settings", settings={"effortLevel": None})
check(settings_of(f, "s4")["applied"]["effort"] == "xhigh", "null returns to the saved effort")
with open(os.path.join(cfg, "settings.json"), "w") as out:
    out.write(json.dumps({"model": "haiku"}))
check(settings_of(f, "s5")["applied"]["model"] == "claude-sonnet-5-5", "a running host keeps its model when the file changes")
f.close()
for settings, want in (({"model": "opusplan"}, ("claude-sonnet-5-5", "opusplan")), ({}, ("claude-opus-5-5", None)),
                       ({"model": "default"}, ("default", "default")), ("{", ("claude-opus-5-5", None))):
    sid = str(uuid.uuid4())
    f = Fake("--session-id", sid, config=model_config(f"shape-{len(json.dumps(settings))}", settings))
    init(f)
    got = settings_of(f, "s")
    check((got["applied"]["model"], got["effective"].get("model")) == want, f"{settings}: {got['applied']} {got['effective']}")
    f.close()

scenario = "model: /model, /effort and /fast typed"
cfg = CONFIG
sid = str(uuid.uuid4())
f = Fake("--session-id", sid, config=cfg)
init(f)
rec_results = {}
for l in MS:
    if l.get("type") == "result" and isinstance(l.get("result"), str):
        rec_results.setdefault(l["result"].split(" ")[0] + l["result"][:20], l["result"])
for typed, want in (("/model", "Current model: `Opus 5.5` (effort: medium)\n" + fake.MODEL_USAGE), ("/effort", fake.EFFORT_USAGE),
                    ("/fast", fake.FAST_TEXT), ("/model haiku", "Set model to `Haiku 5.5` for this session only"),
                    ("/effort low", "Set effort level to low (this session only): " + fake.EFFORT_TEXT["low"])):
    p = f.prompt(typed, sid)
    turn = f.idle()
    res = next(l for l in turn if l.get("type") == "result")
    check(res["result"] == want and res["num_turns"] == 0, f"{typed} answers {res['result']!r}")
    check(want in {l.get("result") for l in MS if l.get("type") == "result"} or typed in ("/model",),
          f"{typed}'s answer is the recording's: {want!r}")
    lines = file_lines_in(cfg, sid)
    at = next(i for i, l in enumerate(lines) if l.get("uuid") == p)
    arg = typed.split(" ", 1)[1] if " " in typed else ""
    check(lines[at - 1].get("isMeta") and f"<command-args>{arg}</command-args>" in lines[at]["message"]["content"]
          and lines[at + 1].get("subtype") == "local_command" and want in lines[at + 1]["content"],
          f"{typed}: the caveat, the command and its answer in the file, as recorded")
check(settings_of(f, "after")["applied"] == {"model": "claude-haiku-5-5", "effort": "low", "ultracode": False,
                                             "ultracodeRequested": False, "ultracodeAvailable": True},
      "the typed commands changed the model and effort")
for typed, want, on in (("/effort ultracode", "Ultracode on (this session only): dynamic workflows on every task. Effort stays low.", True),
                        ("/effort ultracode off", "Ultracode off. Effort stays low.", False)):
    f.prompt(typed, sid)
    res = next(l for l in f.idle() if l.get("type") == "result")
    check(res["result"] == want and res["num_turns"] == 0, f"{typed} answers as 2.1.336 does: {res['result']!r}")
    check(settings_of(f, f"after {typed}")["applied"]["ultracode"] is on, f"{typed}: ultracode {on}")

scenario = "model: set_model's lines"
before = len(file_lines_in(cfg, sid))
got = control(f, "switch", "set_model", model="sonnet")
lines = file_lines_in(cfg, sid)[before:]
replayed = [l for l in f.seen if l.get("type") == "user" and l.get("isReplay") and "Set model to" in str(l["message"]["content"])]
check(len(lines) == 3 and lines[0].get("isMeta") and "<command-args>sonnet</command-args>" in lines[1]["message"]["content"]
      and lines[2]["message"]["content"] == "<local-command-stdout>Set model to `sonnet (claude-sonnet-5-5)`</local-command-stdout>",
      f"idle: the three /model lines at once: {[l['message']['content'][:40] for l in lines]}")
rec_switch = next(l for l in MS if l.get("type") == "user" and "haiku (claude-haiku-5-5)" in str(l["message"]["content"]))
check(replayed and sorted(replayed[-1]) == sorted(rec_switch), "its stdout line, shaped as recorded")
f.prompt("tool bash hold=running", sid)
held_at(f, sid, "running")
mid = len(file_lines_in(cfg, sid))
control(f, "mid-switch", "set_model", model="haiku")
check(len(file_lines_in(cfg, sid)) == mid, "mid-turn, nothing lands in the file yet")
hold("release", "running", sid=sid)
f.idle()
lines = file_lines_in(cfg, sid)
last_reply = max(i for i, l in enumerate(lines) if l.get("type") == "assistant")
tail = [i for i, l in enumerate(lines) if "<command-args>haiku</command-args>" in str((l.get("message") or {}).get("content"))]
check(tail and tail[-1] > last_reply, "the mid-turn switch's lines land after the reply's last line")
f.close()

scenario = "model: a model Claude does not have"
cfg = model_config("gone")
sid = str(uuid.uuid4())
f = Fake("--session-id", sid, "--model", "gone-model-9", config=cfg)
init(f)
f.prompt("hello", sid)
turn = f.idle()
err = next(l for l in turn if l.get("type") == "assistant")
res = next(l for l in turn if l.get("type") == "result")
check(err.get("error") == "model_not_found" and err.get("is_api_error_message") and res["is_error"]
      and "gone-model-9" in err["message"]["content"][0]["text"], f"the prompt fails with model_not_found: {err.get('error')}")
check(next(l for l in file_lines_in(cfg, sid) if l.get("type") == "assistant").get("error") == "model_not_found", "and in the file")
check(f.p.poll() is None, "the host stays up")
control(f, "back", "set_model", model="default")
f.prompt("hello again", sid)
turn = f.idle()
check({l["message"]["model"] for l in turn if l.get("type") == "assistant"} == {"claude-opus-5-5"}, "a set_model to a listed model ends it")
f.close()

scenario = "model: the thinking display"
cfg = model_config("display")
for env_on in (False, True):
    sid = str(uuid.uuid4())
    f = Fake("--session-id", sid, config=cfg, env=fake_env(cfg, **({"FAKE_CLAUDE_SUMMARIES": "1"} if env_on else {})))
    init(f)
    check(settings_of(f, "s")["effective"]["showThinkingSummaries"] is env_on, "showThinkingSummaries from FAKE_CLAUDE_SUMMARIES")
    if env_on:
        control(f, "display", "set_max_thinking_tokens", thinking_display="summarized")
    f.prompt("reply", sid)
    turn = f.idle()
    thought = text_of_deltas(turn, "thinking_delta")
    check(bool(thought) is env_on, f"summaries only once asked for (FAKE_CLAUDE_SUMMARIES={env_on}): {thought!r}")
    if env_on:
        control(f, "clear", "set_max_thinking_tokens", thinking_display=None)
        f.prompt("reply", sid)
        check(text_of_deltas(f.idle(), "thinking_delta") == "", "null clears them")
    f.close()
# ccm's correction arrives after the prompt: the stand-in reads it before the turn's thinking.
sid = str(uuid.uuid4())
f = Fake("--session-id", sid, config=cfg, env=fake_env(cfg, FAKE_CLAUDE_SUMMARIES="1"))
init(f)
settings_of(f, "s")
f.prompt("reply", sid)
f.send({"type": "control_request", "request_id": "late", "request": {"subtype": "set_max_thinking_tokens", "thinking_display": "summarized"}})
check(text_of_deltas(f.idle(), "thinking_delta") == fake.REPLY_THINKING, "a correction written behind the prompt still applies")
f.close()
# A fixture turns the setting on with a file in the stand-in's control folder.
cfg = model_config("display-file")
os.makedirs(os.path.join(cfg, "fake-claude"), exist_ok=True)
open(os.path.join(cfg, "fake-claude", "summaries"), "w").close()
f = Fake("--session-id", str(uuid.uuid4()), config=cfg)
init(f)
check(settings_of(f, "s")["effective"]["showThinkingSummaries"] is True, "the summaries file turns the setting on")
f.close()

scenario = "all"
if failures:
    raise SystemExit(f"fake_claude_test: {len(failures)} failed")
print("fake_claude_test: echo, resume, ask, ask-deny, titles, hold, context, slash, fail, crash, error KIND, refusal, holds, control, B's scenarios "
      "and holds, the queue, replay, pace, linger, sandbox-cleanup, clock, fixtures: all passed")
PY
