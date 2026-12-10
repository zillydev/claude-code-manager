#!/usr/bin/env bash
# The recording tools on scratch data: scripts/sdk-wire.sh on a made-up SDK package, scripts/sanitize on captures with
# planted personal data, scripts/claude-tap and scripts/record driving a small claude stand-in on a scratch config dir.
set -euo pipefail

CHECKOUT="$(cd "$(dirname "$0")/../.." && pwd -P)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
SANITIZE="${SANITIZE:-$CHECKOUT/scripts/sanitize}"

for v in $(compgen -e); do
  if [[ "$v" == CLAUDE* ]]; then unset "$v"; fi
done

python3 -I - "$CHECKOUT" "$TMP" "$SANITIZE" <<'PY'
import json, os, pwd, subprocess, sys

checkout, tmp, sanitize = sys.argv[1:]
failures = []


def check(cond, what):
    if not cond:
        failures.append(what)
        print(f"FAIL {part}: {what}", file=sys.stderr)


def run(*argv, env=None, **kw):
    return subprocess.run(argv, capture_output=True, text=True, env={**os.environ, **(env or {})}, **kw)


# --- sdk-wire.sh on a made-up package ---
part = "sdk-wire"
pkg = os.path.join(tmp, "pkg")
os.makedirs(pkg)
json.dump({"version": "0.3.999", "claudeCodeVersion": "2.1.999"}, open(os.path.join(pkg, "package.json"), "w"))
DTS = """
/** A doc comment with 'quotes' and a { brace. */
declare type StdoutMessage = coreTypes.SDKMessage | SDKControlRequest | SDKKeepAliveMessage;
declare namespace coreTypes { export { SDKMessage } }
export declare type SDKMessage = SDKAssistantMessage | SDKResultMessage | SDKStatusMessage | SDKTagged;
export declare type SDKAssistantMessage = { type: 'assistant'; message: { content: string; }; };
export declare type SDKResultMessage = { type: 'result'; subtype: 'success'; } | {
    type: 'result';
    subtype: 'error_a' | 'error_b';
};
export declare type SDKStatusMessage = { type: 'system'; subtype: 'status'; status: 'compacting' | null; };
export declare type SDKTagged = Base & { type: 'tagged'; };
declare type Base = { uuid: string; };
declare type SDKKeepAliveMessage = { type: 'keep_alive'; };
export declare type SDKControlRequest = { type: 'control_request'; request: SDKControlRequestInner; };
declare type SDKControlRequestInner = SDKControlInterruptRequest | SDKControlPermissionRequest | SDKControlMcpMessageRequest;
declare type SDKControlInterruptRequest = { subtype: 'interrupt'; };
declare type SDKControlPermissionRequest = { subtype: 'can_use_tool'; tool_name: string; };
declare type SDKControlMcpMessageRequest = { subtype: 'mcp_message'; };
"""
open(os.path.join(pkg, "sdk.d.ts"), "w").write(DTS)
out = os.path.join(tmp, "wire.txt")
r = run(os.path.join(checkout, "scripts", "sdk-wire.sh"), "--from", pkg, "--out", out)
check(r.returncode == 0, f"a literal SDK parses: {r.stderr}")
want = ["# @anthropic-ai/claude-agent-sdk 0.3.999, claude 2.1.999", "assistant", "keep_alive", "result/error_a",
        "result/error_b", "result/success", "system/status", "tagged", "control_request/can_use_tool cli",
        "control_request/interrupt host", "control_request/mcp_message cli", "control_request/mcp_message host"]
check(r.returncode == 0 and open(out).read().splitlines() == want, f"the list: {open(out).read() if r.returncode == 0 else ''}")
check("7 stdout types (1 system, 3 result), 3 control requests" in r.stdout, f"the counts: {r.stdout}")
r = run(os.path.join(checkout, "scripts", "sdk-wire.sh"), "--from", pkg, "--out", out, "--claude", "2.1.1")
check(r.returncode != 0 and "not 2.1.1" in r.stderr, f"a package for another claude fails: {r.stderr}")
open(os.path.join(pkg, "sdk.d.ts"), "w").write(DTS.replace("subtype: 'interrupt'", "subtype: 'brand_new_request'"))
r = run(os.path.join(checkout, "scripts", "sdk-wire.sh"), "--from", pkg, "--out", out)
check(r.returncode != 0 and "brand_new_request" in r.stderr, f"a request subtype of no known sender fails: {r.stderr}")
open(os.path.join(pkg, "sdk.d.ts"), "w").write(DTS.replace("subtype: 'status';", "subtype: string;"))
r = run(os.path.join(checkout, "scripts", "sdk-wire.sh"), "--from", pkg, "--out", out)
check(r.returncode != 0 and "not a string literal: string" in r.stderr, f"a non-literal member fails: {r.stderr}")

# --- sanitize ---
part = "sanitize"
HOME = "/Users/jplanted"
NAME, LOGIN, EMAIL, ORG = "Jane Plantedoe", "jplanted", "jane@planted.example", "Plantedoe Holdings"
OTHER_EMAIL = "jane.elsewhere@planted.example"
CWD = f"{HOME}/scratch/rec work"
CONFIG = f"{HOME}/.config/claude-code-manager/agents/claude"
PLANTED = {"home": HOME, "name": NAME, "login": LOGIN, "email": EMAIL, "organization": ORG}
ENV = {"SANITIZE_HOME": HOME, "SANITIZE_NAMES": f"{NAME},{LOGIN}", "SANITIZE_EMAILS": f"{EMAIL},{OTHER_EMAIL}"}
dashed = "-Users-jplanted-scratch-rec-work"


def capture(path, lines, env=None, args=None):
    with open(path, "w") as f:
        f.write(json.dumps({"t": 0, "meta": {"claude": "2.1.999", "scenario": "planted", "args": args or ["-p"],
                                             "env": env or {"CLAUDE_CONFIG_DIR": CONFIG}}}) + "\n")
        for l in lines:
            f.write(json.dumps(l) + "\n")


init_response = json.dumps({"type": "control_response", "response": {"subtype": "success", "request_id": "r1", "response": {
    "pid": 48213, "account": {"email": EMAIL, "organization": ORG, "subscriptionType": "Claude Max"},
    "stored_login_organization_uuid": "3d0e5bc4-9f60-4132-be5c-7a8b9c0d1e2f",
    "credential_expires_at": "2026-12-01T10:00:00.000Z"}}}, separators=(",", ":"))
system_init = json.dumps({"type": "system", "subtype": "init", "cwd": CWD, "tools": ["Bash", "mcp__planted__tool"],
                          "session_id": "s-1", "uuid": "u-1"}, separators=(",", ":"))
untouched = '{"type":"result","subtype":"success","total_cost_usd":0.0123,"usage":{"input_tokens":5},"uuid":"u-9"}'
tool_result = json.dumps({"type": "user", "message": {"content": [{"type": "tool_result", "content": f"wrote {CWD}/a.txt and {HOME}/notes.md"}]},
                          "timestamp": "2026-11-25T10:00:00.000Z"}, separators=(",", ":"))
context_line = json.dumps({"type": "attachment", "attachment": {"context": {"userEmail": f"The user's email address is {EMAIL}."}},
                           "text": f"Works for {ORG.upper()}"}, separators=(",", ":"))
file_line = json.dumps({"cwd": CWD, "sessionId": "s-1", "uuid": "u-2", "timestamp": "2026-11-25T10:00:01.000Z"}, separators=(",", ":"))
clean_in = os.path.join(tmp, "clean.jsonl")
capture(clean_in, [
    {"t": 1, "stdin": '{"type":"control_request","request_id":"r1","request":{"subtype":"initialize"}}'},
    {"t": 150, "stdout": init_response},
    {"t": 180, "stdout": system_init},
    {"t": 200, "stdout": tool_result},
    {"t": 210, "file": file_line, "path": f"{dashed}/s-1.jsonl"},
    {"t": 220, "stderr": f"warning: {CONFIG}/settings.json is new"},
    {"t": 230, "stdout": untouched},
    {"t": 240, "file": context_line, "path": f"{dashed}/s-1.jsonl"},
    {"t": 250, "file": '{"type":"session-owner","accountUuid":"1b8c39a2-7d4e-4f10-9c3a-5e6f7a8b9c0d","organizationUuid":"2c9d4ab3-8e5f-4021-ad4b-6f7a8b9c0d1e"}', "path": "s-1.jsonl"},
    {"t": 260, "file": '{"type":"attachment","attachment":{"type":"credential_org","organizationUuid":"2c9d4ab3-8e5f-4021-ad4b-6f7a8b9c0d1e"}}', "path": "s-1.jsonl"},
])
clean_out = os.path.join(tmp, "clean.out.jsonl")
r = run(sanitize, clean_in, clean_out, env=ENV)
check(r.returncode == 0, f"a capture whose personal data sits where the rules reach passes: {r.stderr}")
text = open(clean_out).read() if os.path.exists(clean_out) else ""
for kind, value in PLANTED.items():
    check(value.lower() not in text.lower(), f"the planted {kind} is gone")
check(dashed not in text, "the dashed project dir is gone")
lines = [json.loads(l) for l in text.splitlines()]
if len(lines) == 11:
    zero = "00000000-0000-4000-8000-000000000000"
    check(json.loads(lines[9]["file"]) == {"type": "session-owner", "accountUuid": zero, "organizationUuid": zero}
          and json.loads(lines[10]["file"])["attachment"]["organizationUuid"] == zero, f"account ids: {lines[9:]}")
    ctx = json.loads(lines[8]["file"])
    check(ctx["attachment"]["context"]["userEmail"] == "The user's email address is user@example.com."
          and ctx["text"] == "Works for the organization", f"the account's email and organization in text: {ctx}")
    resp = json.loads(lines[2]["stdout"])["response"]["response"]
    check(resp["pid"] == 1 and resp["credential_expires_at"] == "2100-01-01T00:00:00.000Z", f"constants: {resp}")
    check(resp["account"] == {"subscriptionType": "Claude Max"}, f"email and organization removed: {resp['account']}")
    check(resp["stored_login_organization_uuid"] == zero, f"initialize's stored login organization zeroed: {resp}")
    init = json.loads(lines[3]["stdout"])
    check(init["cwd"] == "/work" and init["tools"] == ["Bash", "mcp__planted__tool"], f"cwd placeholder, tools kept: {init}")
    check(json.loads(lines[4]["stdout"])["message"]["content"][0]["content"] == "wrote /work/a.txt and /home/user/notes.md",
          "paths inside text")
    check(json.loads(lines[4]["stdout"])["timestamp"] == "2026-11-25T10:00:00.000Z", "timestamps kept")
    check(lines[5]["path"] == "-work/s-1.jsonl" and json.loads(lines[5]["file"])["cwd"] == "/work", f"file lines: {lines[5]}")
    check(lines[6]["stderr"] == "warning: /config/settings.json is new", f"the config dir: {lines[6]}")
    check(lines[7]["stdout"] == untouched, "a line nothing matched is byte for byte")
    check(lines[0]["meta"]["env"]["CLAUDE_CONFIG_DIR"] == "/config", f"the meta line: {lines[0]}")
else:
    check(False, f"11 lines out: {len(lines)}")

leak_in = os.path.join(tmp, "leak.jsonl")
capture(leak_in, [
    {"t": 1, "stdout": init_response},
    {"t": 2, "stdout": json.dumps({"type": "assistant", "message": {"content": [{"type": "text", "text": f"Hi {NAME}, I will mail {OTHER_EMAIL}."}]}})},
    {"t": 3, "stderr": f"run by {LOGIN}"},
])
leak_out = os.path.join(tmp, "leak.out.jsonl")
r = run(sanitize, leak_in, leak_out, env=ENV)
check(r.returncode == 1, f"planted data in text fails the check: {r.returncode}")
check(not os.path.exists(leak_out), "nothing is written when the check fails")
said = r.stdout + r.stderr
for kind, value in PLANTED.items():
    check(value.lower() not in said.lower(), f"the check does not print the planted {kind}")
check("name on line 3 (stdout)" in said and "email on line 3 (stdout)" in said and "name on line 4 (stderr)" in said,
      f"the check names the kind and the line: {said}")

# Deltas: a path, the account's email and a name split across a block's deltas are rewritten or caught as one text.
def delta(index, kind, field, text, parent=None):
    return {"t": 5, "stdout": json.dumps({"type": "stream_event", "parent_tool_use_id": parent, "event": {
        "type": "content_block_delta", "index": index, "delta": {"type": kind, field: text}}}, separators=(",", ":"))}
start = lambda mid: {"t": 4, "stdout": json.dumps({"type": "stream_event", "parent_tool_use_id": None,
                                                   "event": {"type": "message_start", "message": {"id": mid}}})}
split_in = os.path.join(tmp, "split.jsonl")
path = f'{{"file_path": "{CWD}/notes.txt", "note": "{HOME}/x"}}'
cuts = [7, 25, 33, 52, 60]
pieces = [path[i:j] for i, j in zip([0] + cuts, cuts + [len(path)])]
capture(split_in, [{"t": 1, "stdout": init_response}, start("m1")]
        + [delta(0, "input_json_delta", "partial_json", piece) for piece in pieces]
        + [delta(1, "text_delta", "text", t) for t in ["Mail jane@plan", "ted.example ", "today."]])
split_out = os.path.join(tmp, "split.out.jsonl")
r = run(sanitize, "--cwd", CWD, split_in, split_out, env=ENV)
check(r.returncode == 0, f"split values in reach pass: {r.stderr}")
if r.returncode == 0:
    out_lines = [json.loads(json.loads(l)["stdout"]) for l in open(split_out) if '"stdout"' in l]
    deltas = [l["event"]["delta"] for l in out_lines if l.get("type") == "stream_event" and l["event"]["type"] == "content_block_delta"]
    joined = "".join(d.get("partial_json", "") for d in deltas)
    check(json.loads(joined) == {"file_path": "/work/notes.txt", "note": "/home/user/x"}, f"a path split across deltas: {joined}")
    check("".join(d.get("text", "") for d in deltas) == "Mail user@example.com today.", f"an email split across deltas: {deltas}")
    check(len(deltas) == len(pieces) + 3, "every delta line is kept")
capture(split_in, [start("m1")] + [delta(0, "text_delta", "text", t) for t in ["Hi Jane Plan", "tedoe."]])
r = run(sanitize, split_in, split_out + ".2", env=ENV)
check(r.returncode == 1 and "name in the deltas" in r.stderr and NAME.lower() not in r.stderr.lower(),
      f"a name split across deltas fails the check: {r.stderr}")

# Time zones name a place: every IANA name, legacy aliases included, becomes UTC wherever it appears.
tz_in = os.path.join(tmp, "tz.jsonl")
capture(tz_in, [
    {"t": 1, "stdout": json.dumps({"type": "assistant", "message": {"content": [{"type": "text",
        "text": "resets Dec 2 at 6:30pm (Europe/Kiev); also America/Argentina/Buenos_Aires and Etc/GMT+5; Japan stays"}]}},
        separators=(",", ":"))},
    {"t": 2, "file": '{"timezone":"America/Buenos_Aires","note":"Europe/Berlin-ish"}', "path": "s.jsonl"},
    start("m2"),
    delta(0, "text_delta", "text", "zone Europe/Ki"),
    delta(0, "text_delta", "text", "ev here"),
])
tz_out = os.path.join(tmp, "tz.out.jsonl")
r = run(sanitize, tz_in, tz_out, env=ENV)
check(r.returncode == 0, f"time zones: {r.stderr}")
if r.returncode == 0:
    recs = [json.loads(l) for l in open(tz_out)]
    said = json.loads(recs[1]["stdout"])["message"]["content"][0]["text"]
    check(said == "resets Dec 2 at 6:30pm (UTC); also UTC and UTC; Japan stays", f"time zones in text: {said}")
    check(json.loads(recs[2]["file"]) == {"timezone": "UTC", "note": "UTC-ish"}, f"time zones in fields: {recs[2]}")
    joined = "".join(json.loads(r["stdout"])["event"]["delta"]["text"] for r in recs[4:])
    check(joined == "zone UTC here", f"a time zone split across deltas: {joined}")

# Sockets, a task's output file, connector ids and the API stand-in's port become placeholders; meta keeps only the
# arguments and variables it knows.
uid = os.getuid()
paths_in = os.path.join(tmp, "paths.jsonl")
capture(paths_in, [
    {"t": 1, "stdout": json.dumps({"type": "system", "subtype": "init", "messaging_socket_path": "/tmp/cc-socks/48213.sock",
                                   "mcp_servers": [{"name": "a", "id": "mcpsrv_01ABCdefGHIjklMNOpqrSTuv"},
                                                   {"name": "b", "id": "mcpsrv_01ZYXwvuTSRqpoNMLkjiHGfe"}]}, separators=(",", ":"))},
    {"t": 2, "stdout": json.dumps({"type": "system", "subtype": "task_started", "output_file":
                                   f"/private/tmp/claude-{uid}/-work/s-1/tasks/b1.output", "again": "mcpsrv_01ABCdefGHIjklMNOpqrSTuv",
                                   "base": "http://127.0.0.1:51520/v1"}, separators=(",", ":"))},
    {"t": 3, "stderr": f"see /tmp/claude-{uid}/x and http://127.0.0.1:51520"},
], env={"CLAUDE_CONFIG_DIR": CONFIG, "ANTHROPIC_BASE_URL": "http://127.0.0.1:51520", "CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS": "1",
        "CM_STRAY": "x", "HTTPS_PROXY": "http://proxy.internal:3128"},
   args=["-p", "--input-format", "stream-json", "--add-dir", f"{HOME}/secret-project", "--session-id", "11111111-2222-4333-8444-555555555555"])
paths_out = os.path.join(tmp, "paths.out.jsonl")
r = run(sanitize, paths_in, paths_out, env=ENV)
check(r.returncode == 0, f"sockets and ports: {r.stderr}")
if r.returncode == 0:
    recs = [json.loads(l) for l in open(paths_out)]
    init, task = json.loads(recs[1]["stdout"]), json.loads(recs[2]["stdout"])
    check(init["messaging_socket_path"] == "/tmp/cc-socks/1.sock", f"the socket: {init}")
    ids = [m["id"] for m in init["mcp_servers"]]
    check(ids == ["mcpsrv_000000000000000000000001", "mcpsrv_000000000000000000000002"] and task["again"] == ids[0],
          f"connector ids, one constant each: {ids} {task['again']}")
    check(task["output_file"] == "/tmp/claude/-work/s-1/tasks/b1.output" and task["base"] == "http://127.0.0.1:0/v1",
          f"the output file and the base URL: {task}")
    check(recs[3]["stderr"] == "see /tmp/claude/x and http://127.0.0.1:0", f"in text: {recs[3]}")
    meta = recs[0]["meta"]
    check(meta["env"] == {"CLAUDE_CONFIG_DIR": "/config", "ANTHROPIC_BASE_URL": "http://127.0.0.1:0",
                          "CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS": "1"}, f"meta.env by allow-list: {meta['env']}")
    check(meta["args"] == ["-p", "--input-format", "stream-json", "<arg>", "<arg>", "--session-id",
                           "11111111-2222-4333-8444-555555555555"], f"meta.args by allow-list: {meta['args']}")

# The account's own organization, names and email, read from the config dir's .claude.json, are caught even where
# no key in the capture names them; so is each 4-letter word of a name, and the hostname.
account_dir = os.path.join(tmp, "account-config")
os.makedirs(account_dir)
json.dump({"oauthAccount": {"organizationName": "Plantedco Holdings", "emailAddress": "acct@planted.example",
                            "fullName": "Janet Plantedoe", "displayName": "Jplant"}}, open(os.path.join(account_dir, ".claude.json"), "w"))
for what, text, extra in [
    ("organization", "billed to Plantedco Holdings", {}),
    ("email", "mail acct@planted.example", {}),
    ("name", "signed Janet", {}),
    ("name", "PLANTEDOE wrote", {}),
    ("hostname", "on pl-host-7.local", {"SANITIZE_HOSTS": "pl-host-7.local"}),
]:
    acct_in = os.path.join(tmp, "account.jsonl")
    capture(acct_in, [{"t": 1, "stderr": text}])
    r = run(sanitize, "--config", account_dir, acct_in, os.path.join(tmp, "account.out.jsonl"), env=ENV | extra)
    check(r.returncode == 1 and f"user's {what} on line 2" in r.stderr and text.split()[-1].lower() not in r.stderr.lower(),
          f"{what} in text is caught: {r.stderr}")

# Size: session-file lines ccm never reads go, the big chained attachments keep their place in the chain with their
# body elided, and the initialize answer's long lists keep 3 entries unless --keep-init-lists.
trim_in = os.path.join(tmp, "trim.jsonl")
init_answer = {"type": "control_response", "response": {"subtype": "success", "request_id": "r1", "response": {
    "session_state": "idle", "commands": [{"name": f"c{i}"} for i in range(5)], "agents": [{"name": f"a{i}"} for i in range(4)],
    "models": [{"value": f"m{i}"} for i in range(5)], "output_style": "default"}}}
snapshot = {"type": "attachment", "uuid": "u-2", "parentUuid": "u-1", "timestamp": "2026-11-25T10:00:00.000Z", "sessionId": "s-1",
            "cwd": CWD, "attachment": {"type": "prompt_snapshot", "systemPrompt": "x" * 5000, "tools": ["Read"]}}
dated = '{"type":"attachment","uuid":"u-3","parentUuid":"u-2","attachment":{"type":"date","date":"2026-11-25"}}'
capture(trim_in, [
    {"t": 1, "stdin": '{"type":"control_request","request_id":"r1","request":{"subtype":"initialize"}}'},
    {"t": 2, "stdout": json.dumps(init_answer, separators=(",", ":"))},
    {"t": 3, "file": '{"type":"user","uuid":"u-1","parentUuid":null}', "path": "s-1.jsonl"},
    {"t": 4, "file": '{"type":"api-request-shape","sessionId":"s-1","shape":{"tools":[]}}', "path": "s-1.jsonl"},
    {"t": 5, "file": '{"type":"api-request-blob","hash":"h","message":{"content":[]}}', "path": "s-1.jsonl"},
    {"t": 6, "file": json.dumps(snapshot, separators=(",", ":")), "path": "s-1.jsonl"},
    {"t": 7, "file": dated, "path": "s-1.jsonl"},
])
for keep in (False, True):
    trim_out = os.path.join(tmp, f"trim-{keep}.out.jsonl")
    r = run(sanitize, *(["--keep-init-lists"] if keep else []), trim_in, trim_out, env=ENV)
    check(r.returncode == 0, f"trimming: {r.stderr}")
    if r.returncode:
        continue
    recs = [json.loads(l) for l in open(trim_out)]
    files = [json.loads(r["file"]) for r in recs if "file" in r]
    check([f["type"] for f in files] == ["user", "attachment", "attachment"], f"api-request-shape and -blob are dropped: {files}")
    check(files[1] == {"type": "attachment", "uuid": "u-2", "parentUuid": "u-1", "timestamp": "2026-11-25T10:00:00.000Z",
                       "attachment": {"type": "prompt_snapshot", "elided": True}}, f"a prompt_snapshot is elided: {files[1]}")
    check(json.dumps(files[2], separators=(",", ":")) == dated, "other attachments are kept")
    answer = json.loads(recs[2]["stdout"])["response"]["response"]
    lens = [len(answer[k]) for k in ("commands", "agents", "models")]
    check(answer["session_state"] == "idle" and answer["output_style"] == "default" and lens == ([5, 4, 5] if keep else [3, 3, 3]),
          f"the initialize answer's lists (keep={keep}): {lens}")

# The real identity, read here and never printed: planted in text, caught, and absent from what sanitize says.
part = "sanitize-real"
me = pwd.getpwuid(os.getuid())
import socket
scutil = [subprocess.run(["scutil", "--get", k], capture_output=True, text=True).stdout.strip() for k in ("ComputerName", "LocalHostName")]
real = [v for v in (me.pw_name, me.pw_dir, me.pw_gecos.split(",")[0], socket.gethostname(), *scutil) if len(v) >= 3]
real_in = os.path.join(tmp, "real.jsonl")
capture(real_in, [{"t": 1, "stderr": "by " + " and ".join(v.upper() for v in real)}])
r = run(sanitize, real_in, os.path.join(tmp, "real.out.jsonl"))
check(r.returncode == 1, "the real name and home in text fail the check")
said = (r.stdout + r.stderr).lower()
check(not any(v.lower() in said for v in real), "the check never prints the real values")

# --- claude-tap, around a stand-in ---
part = "tap"
import re, select, shutil, uuid
TAP = os.path.join(checkout, "scripts", "claude-tap")
VERSION = "2.1.999"
# Just enough of `claude -p --input-format stream-json` for the tap and record: initialize and set_model answered, a
# turn per prompt written to the session file (with its cwd, as the real one does) and echoed, "ask …" asking an
# AskUserQuestion, "hold …" streaming until an interrupt and "crash …" dying mid-turn.
STUB = os.path.join(tmp, "stand-in", "claude")
os.makedirs(os.path.dirname(STUB))
with open(STUB, "w") as f:
    f.write("""#!/usr/bin/env python3
import json, os, re, sys, uuid
args = sys.argv[1:]
sid = next((args[i + 1] for i, a in enumerate(args[:-1]) if a in ("--session-id", "--resume")), None)
cwd = os.getcwd()
project = os.path.join(os.environ["CLAUDE_CONFIG_DIR"], "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
asked = 0

def out(obj):
    print(json.dumps(obj), flush=True)

def ok(rid, response=None):
    out({"type": "control_response", "response": {"subtype": "success", "request_id": rid, "response": response or {}}})

def file(obj):
    os.makedirs(project, exist_ok=True)
    with open(os.path.join(project, sid + ".jsonl"), "a") as f:
        f.write(json.dumps({**obj, "sessionId": sid, "cwd": cwd}) + "\\n")

def state(name):
    out({"type": "system", "subtype": "session_state_changed", "state": name, "session_id": sid})

def reply(text, uid, subtype="success"):
    if subtype == "success":
        message = {"role": "assistant", "content": [{"type": "text", "text": text}]}
        file({"type": "assistant", "uuid": str(uuid.uuid4()), "message": message})
        out({"type": "assistant", "message": message, "session_id": sid})
    out({"type": "result", "subtype": subtype, "is_error": subtype != "success", "result": text, "session_id": sid})
    out({"type": "command_lifecycle", "command_uuid": uid, "state": "completed"})
    state("idle")

def read():
    line = sys.stdin.readline()
    return json.loads(line) if line.strip() else None

def turn(msg):
    global asked
    text, uid = msg["message"]["content"], msg.get("uuid") or str(uuid.uuid4())
    file({"type": "user", "uuid": uid, "message": msg["message"]})
    out({**msg, "isReplay": True})
    state("running")
    if text.startswith("crash"):
        print("claude: crashed mid-turn", file=sys.stderr, flush=True)
        sys.exit(1)
    if text.startswith("ask"):
        asked += 1
        rid = f"ask-{asked}"
        question = {"question": "Which one?", "header": "Pick", "multiSelect": False,
                    "options": [{"label": "Alpha", "description": "a"}, {"label": "Beta", "description": "b"}]}
        out({"type": "control_request", "request_id": rid, "request": {"subtype": "can_use_tool",
             "tool_name": "AskUserQuestion", "input": {"questions": [question]}}})
        while (got := read()) and not (got.get("type") == "control_response" and got["response"]["request_id"] == rid):
            pass
        return reply("Answered.", uid)
    if text.startswith("hold"):
        out({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "Hel"}},
             "session_id": sid})
        while (got := read()) and not (got.get("type") == "control_request" and got["request"]["subtype"] == "interrupt"):
            pass
        if got:
            ok(got["request_id"])
        return reply("", uid, "error_during_execution")
    reply("Echo: " + text, uid)

while (msg := read()) is not None:
    if msg.get("type") == "control_request":
        info = {"claude_code_version": "%s", "commands": [], "models": []} if msg["request"]["subtype"] == "initialize" else None
        ok(msg["request_id"], info)
    elif msg.get("type") == "user":
        turn(msg)
""" % VERSION)
os.chmod(STUB, 0o755)
HOST = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
        "--include-partial-messages", "--replay-user-messages", "--permission-prompt-tool", "stdio",
        "--dangerously-skip-permissions"]
SECRET = "planted-oauth-token-value"
config = os.path.join(tmp, "config")
work = os.path.join(tmp, "work")
os.makedirs(work)
base_env = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE", "CM_"))}
base_env |= {"HOME": tmp, "CLAUDE_CONFIG_DIR": config, "CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS": "1",
             "CLAUDE_CODE_OAUTH_TOKEN": SECRET}


class Tapped:
    def __init__(self, args, env, tap=TAP):
        self.p = subprocess.Popen([tap, *args], cwd=work, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE)
        self.sent, self.got, self.buf = [], b"", b""

    def send(self, obj):
        line = json.dumps(obj)
        self.sent.append(line)
        self.p.stdin.write((line + "\n").encode())
        self.p.stdin.flush()

    def until(self, pred):
        fd = self.p.stdout.fileno()
        while True:
            while b"\n" not in self.buf:
                if not select.select([fd], [], [], 10)[0]:
                    raise SystemExit(f"FAIL {part}: no stdout line for 10 s")
                chunk = os.read(fd, 65536)
                if not chunk:
                    raise SystemExit(f"FAIL {part}: stdout ended")
                self.got += chunk
                self.buf += chunk
            raw, self.buf = self.buf.split(b"\n", 1)
            if pred(json.loads(raw)):
                return

    def close(self):
        self.p.stdin.close()
        rest = self.p.stdout.read()
        self.got += rest
        return self.p.wait(timeout=10), self.p.stderr.read().decode()


def turn(t, sid, text):
    t.send({"type": "user", "uuid": str(uuid.uuid4()), "session_id": sid, "parent_tool_use_id": None,
            "message": {"role": "user", "content": text}})
    t.until(lambda l: l.get("subtype") == "session_state_changed" and l.get("state") == "idle")


def capture_of(path):
    recs = [json.loads(l) for l in open(path)]
    by = lambda k: [r[k] for r in recs if k in r]
    return recs, by


sid = str(uuid.uuid4())
cap1 = os.path.join(tmp, "tap-1.jsonl")
t = Tapped([*HOST, "--session-id", sid], base_env | {"CM_TAP_BIN": STUB, "CM_TAP_OUT": cap1})
t.send({"type": "control_request", "request_id": "i1", "request": {"subtype": "initialize"}})
turn(t, sid, "hello there")
code, err = t.close()
check(code == 0, f"the tap exits with the program's code: {code} {err}")
recs, by = capture_of(cap1)
meta = recs[0].get("meta", {})
check(meta.get("claude") == VERSION and meta.get("args") == [*HOST, "--session-id", sid], f"the meta line: {meta}")
check(meta.get("env", {}).get("CLAUDE_CONFIG_DIR") == config and not any(k.startswith("CM_TAP_") for k in meta.get("env", {})),
      f"meta.env: {meta.get('env')}")
check(SECRET not in open(cap1).read(), "a token in the environment is never copied")
check(by("stdin") == t.sent, "stdin lines as written")
check("\n".join(by("stdout")) + "\n" == t.got.decode(), "stdout lines are exactly what passed through")
session = next(os.path.join(config, "projects", d, sid + ".jsonl") for d in os.listdir(os.path.join(config, "projects")))
check(by("file") == open(session).read().splitlines(), "file lines are the session file's, in order")
check({r["path"] for r in recs if "file" in r} == {sid + ".jsonl"}, "file paths are relative to the project dir")
ts = [r["t"] for r in recs]
check(ts == sorted(ts) and ts[0] == 0, "times only grow")

cap2 = os.path.join(tmp, "tap-2.jsonl")
t = Tapped([*HOST, "--resume", sid], base_env | {"CM_TAP_BIN": STUB, "CM_TAP_OUT": cap2})
t.send({"type": "control_request", "request_id": "i1", "request": {"subtype": "initialize"}})
before = len(open(session).read().splitlines())
turn(t, sid, "and again")
t.close()
recs, by = capture_of(cap2)
check(by("file") == open(session).read().splitlines()[before:], "a resume records only the lines it appends")

cap3 = os.path.join(tmp, "tap-3.jsonl")
t = Tapped([*HOST, "--session-id", str(uuid.uuid4())], base_env | {"CM_TAP_BIN": STUB, "CM_TAP_OUT": cap3})
t.send({"type": "control_request", "request_id": "i1", "request": {"subtype": "initialize"}})
t.send({"type": "user", "uuid": str(uuid.uuid4()), "session_id": "x", "parent_tool_use_id": None,
        "message": {"role": "user", "content": "crash now"}})
code, err = t.close()
recs, by = capture_of(cap3)
check(code == 1 and "crashed mid-turn" in err, f"a crash's code and stderr pass through: {code} {err!r}")
check(any("crashed mid-turn" in l for l in by("stderr")), "stderr lines are recorded")

r = run(TAP, "-p", env={k: v for k, v in base_env.items()} | {"CM_TAP_BIN": STUB}, cwd=work, input="")
check(r.returncode != 0 and "CM_TAP_OUT" in r.stderr, f"without CM_TAP_OUT it refuses: {r.stderr}")

# Any claude-speaking program: it writes a subagent file and ends without a newline.
prog = os.path.join(tmp, "made-up-claude")
with open(prog, "w") as f:
    f.write("""#!/usr/bin/env python3
import json, os, sys
sid = sys.argv[sys.argv.index("--session-id") + 1]
sub = os.path.join(os.environ["CLAUDE_CONFIG_DIR"], "projects", "-p", sid, "subagents")
os.makedirs(sub)
with open(os.path.join(sub, "agent-a1.jsonl"), "w") as f:
    f.write('{"isSidechain":true,"agentId":"a1"}\\n')
print(json.dumps({"type": "control_response", "response": {"response": {"claude_code_version": "9.9.9"}}}), flush=True)
sys.stdin.readline()
sys.stdout.write('{"type":"result","subtype":"success"}')
""")
os.chmod(prog, 0o755)
sid2 = str(uuid.uuid4())
cap4 = os.path.join(tmp, "tap-4.jsonl")
t = Tapped(["--session-id", sid2], base_env | {"CM_TAP_BIN": prog, "CM_TAP_OUT": cap4})
t.until(lambda l: l.get("type") == "control_response")
t.send({"type": "user"})
code, _ = t.close()
recs, by = capture_of(cap4)
order = [next(k for k in r if k in ("meta", "stdin", "stdout", "file")) for r in recs]
check(recs[0].get("meta", {}).get("claude") == "9.9.9", "meta.claude is what the program reports")
check(by("file") == ['{"isSidechain":true,"agentId":"a1"}'] and recs[order.index("file")]["path"] == f"{sid2}/subagents/agent-a1.jsonl",
      f"a subagent file's lines, by their path under the project dir: {recs}")
check(order.index("file") < order.index("stdin"), f"a file line is recorded as it lands: {order}")
check(by("stdout")[-1] == '{"type":"result","subtype":"success"}', "a last line without a newline is kept")

# The tap's own fence: a sandbox, a cwd below the home, and the real claude only in this checkout's lane. A refusal
# runs nothing and writes nothing.
part = "tap-refusals"
refused_out = os.path.join(tmp, "refused.jsonl")
real_root = os.path.join(pwd.getpwuid(os.getuid()).pw_dir, ".claude")
os.makedirs(os.path.join(tmp, "notes"), exist_ok=True)
cases = [
    ("no config dir", {k: v for k, v in base_env.items() if k != "CLAUDE_CONFIG_DIR"} | {"CM_TAP_BIN": STUB}, work, "CLAUDE_CONFIG_DIR"),
    ("a relative config dir", base_env | {"CLAUDE_CONFIG_DIR": "config", "CM_TAP_BIN": STUB}, work, "CLAUDE_CONFIG_DIR"),
    ("the real root", base_env | {"CLAUDE_CONFIG_DIR": real_root, "CM_TAP_BIN": STUB}, work, "CLAUDE_CONFIG_DIR"),
    ("inside the real root", base_env | {"CLAUDE_CONFIG_DIR": os.path.join(real_root, "x"), "CM_TAP_BIN": STUB}, work, "CLAUDE_CONFIG_DIR"),
    ("the home as cwd", base_env | {"CM_TAP_BIN": STUB}, tmp, "home directory"),
    ("/ as cwd", base_env | {"CM_TAP_BIN": STUB}, "/", "home directory"),
]
real = shutil.which("claude")
if real:
    cases.append(("the real claude off the lane", base_env | {"CM_TAP_BIN": real}, work, "lane"))
for what, env, cwd, said in cases:
    r = run(TAP, "-p", "--session-id", str(uuid.uuid4()), env=env | {"CM_TAP_OUT": refused_out}, cwd=cwd, input="")
    check(r.returncode == 2 and said in r.stderr and not os.path.exists(refused_out), f"{what} is refused: {r.returncode} {r.stderr}")
# A bare CM_TAP_BIN names what PATH runs, so `claude` is the real claude (any `claude` on PATH counts) and off the lane.
named = os.path.join(tmp, "named-bin")
os.makedirs(named)
ran_marker = os.path.join(tmp, "bare-claude-ran")
with open(os.path.join(named, "claude"), "w") as f:
    f.write(f"#!/bin/sh\ntouch '{ran_marker}'\n")
os.chmod(os.path.join(named, "claude"), 0o755)
for bare in ("claude", "./claude"):
    for leftover in (ran_marker, refused_out):
        if os.path.exists(leftover):
            os.remove(leftover)
    r = run(TAP, "-p", "--session-id", str(uuid.uuid4()), cwd=named if bare.startswith("./") else work, input="",
            env=base_env | {"PATH": named + os.pathsep + base_env["PATH"], "CM_TAP_BIN": bare, "CM_TAP_OUT": refused_out})
    check(r.returncode == 2 and "lane" in r.stderr and not os.path.exists(ran_marker) and not os.path.exists(refused_out),
          f"CM_TAP_BIN={bare} off the lane is refused before anything runs: {r.returncode} {r.stderr}")
r = subprocess.run([TAP, *HOST, "--session-id", str(uuid.uuid4())], cwd=work, stdin=subprocess.DEVNULL, capture_output=True,
                   text=True, timeout=20, env=base_env | {"CM_TAP_BIN": STUB, "CM_TAP_OUT": refused_out})
check(r.returncode == 0, f"stdin from /dev/null is no stdin, not a crash: {r.returncode} {r.stderr}")

# --- record, driving the stand-in ---
part = "record"
RECORD = os.path.join(checkout, "scripts", "record")
scenario = os.path.join(tmp, "ask-then-stop.json")
json.dump({"files": {"notes.txt": "alpha\\n"}, "steps": [
    {"send": "request", "request": {"subtype": "set_model", "model": "haiku"}},
    {"send": "prompt", "text": "hello", "id": "first"},
    {"wait": {"type": "assistant", "message.content.0.type": "text"}},
    {"wait": {"type": "command_lifecycle", "command_uuid": "{uuid:first}", "state": "completed"}},
    {"wait": {"type": "never"}, "optional": True, "timeout": 1},
    {"send": "prompt", "text": "ask me something"},
    {"wait": {"type": "control_request", "request.subtype": "can_use_tool"}, "send": "answer", "answers": [1]},
    {"wait": {"type": "system", "subtype": "session_state_changed", "state": "idle"}},
    {"send": "prompt", "text": "hold the line"},
    {"wait": {"type": "stream_event", "event.delta.type": "text_delta"}, "send": "interrupt"},
    {"wait": {"type": "result"}},
    {"wait": {"type": "system", "subtype": "session_state_changed", "state": "idle"}},
]}, open(scenario, "w"))
rec_config = os.path.join(tmp, "rec-config")
rec_out = os.path.join(tmp, "ask-then-stop.jsonl")
rec_tmp = os.path.join(tmp, "rec-tmp")
os.makedirs(rec_tmp)
rec_env = {k: v for k, v in base_env.items() if k != "CLAUDE_CONFIG_DIR"} | {"TMPDIR": rec_tmp}
r = run(RECORD, scenario, "--claude", STUB, "--sandbox", rec_config, "--out", rec_out, env=rec_env)
check(r.returncode == 0, f"record exits 0: {r.stdout} {r.stderr}")
recs, by = capture_of(rec_out) if os.path.exists(rec_out) else ([{}], lambda k: [])
meta = recs[0].get("meta", {})
check(meta.get("scenario") == "ask-then-stop" and meta.get("claude") == VERSION, f"the meta line: {meta}")
stdin = [json.loads(l) for l in by("stdin")]
stdout = [json.loads(l) for l in by("stdout")]
check([l["type"] for l in stdin] == ["control_request", "control_request", "user", "user", "control_response", "user", "control_request"],
      f"initialize, set_model, prompt, prompt, answer, prompt, interrupt: {[l['type'] for l in stdin]}")
check(stdin[1]["request"] == {"subtype": "set_model", "model": "haiku"} and
      any(l.get("type") == "control_response" and l["response"]["request_id"] == stdin[1]["request_id"] for l in stdout),
      "a request step waits for its response")
asked = next((l for l in stdout if l.get("type") == "control_request"), None)
if asked and len(stdin) == 7:
    answer = stdin[4]["response"]
    q = asked["request"]["input"]["questions"][0]
    check(answer["request_id"] == asked["request_id"] and answer["response"]["updatedInput"]["answers"] == {q["question"]: q["options"][1]["label"]},
          f"the answer names the request and the option: {answer}")
check(any(l.get("subtype") == "error_during_execution" for l in stdout), "the interrupt ended the second turn")
check(all(json.loads(l)["cwd"] == "/work" for l in by("file")) and "rec-config" not in open(rec_out).read(),
      "the recording went through the sanitizer")

# accept_all answers every request still pending; a wait with accept_requests answers each one it reads.
accept_sc = os.path.join(tmp, "accept.json")
json.dump({"steps": [
    {"send": "prompt", "text": "ask me something"},
    {"wait": {"type": "control_request"}},
    {"send": "accept_all"},
    {"wait": {"type": "system", "subtype": "session_state_changed", "state": "idle"}},
    {"send": "prompt", "text": "ask me again"},
    {"wait": {"type": "system", "subtype": "session_state_changed", "state": "idle"}, "accept_requests": True},
]}, open(accept_sc, "w"))
accept_out = os.path.join(tmp, "accept.jsonl")
r = run(RECORD, accept_sc, "--claude", STUB, "--sandbox", rec_config, "--out", accept_out, env=rec_env)
check(r.returncode == 0, f"accept_all and accept_requests: {r.stderr}")
if r.returncode == 0:
    recs, by = capture_of(accept_out)
    asked = [json.loads(l) for l in by("stdout") if json.loads(l).get("type") == "control_request"]
    answers = [json.loads(l)["response"] for l in by("stdin") if json.loads(l).get("type") == "control_response"]
    check(len(asked) == 2 and [a["request_id"] for a in answers] == [q["request_id"] for q in asked]
          and all(a["response"]["updatedInput"]["answers"] == {q["request"]["input"]["questions"][0]["question"]:
                  q["request"]["input"]["questions"][0]["options"][0]["label"]} for a, q in zip(answers, asked)),
          f"each question answered with its first option: {answers}")

# The API stand-in answers a main-loop request itself; nothing here reaches the network.
import importlib.machinery, importlib.util, urllib.request, urllib.error
sys.dont_write_bytecode = True
loader = importlib.machinery.SourceFileLoader("record_mod", RECORD)
rec_mod = importlib.util.module_from_spec(importlib.util.spec_from_loader("record_mod", loader))
loader.exec_module(rec_mod)
api = rec_mod.Api([{"status": 529, "body": {"type": "error", "error": {"type": "overloaded_error"}}, "headers": {"x-should-retry": "true"}}])
try:
    urllib.request.urlopen(urllib.request.Request(api.url + "/v1/messages?beta=true", data=b'{"tools":[]}', method="POST"))
    check(False, "the stub answers 529")
except urllib.error.HTTPError as e:
    check(e.code == 529 and json.loads(e.read())["error"]["type"] == "overloaded_error" and e.headers["x-should-retry"] == "true",
          f"the stub answers 529 with its body and headers: {e.code}")
check((api.requests, api.main_loop, api.stubbed) == (1, 1, 1), "the stub counts what it answered")
api.server.shutdown()
files_dir = os.path.join(tmp, "files-cwd")
os.makedirs(files_dir)
rec_mod.write_files(files_dir, {"notes.txt": "alpha\n", "sub/b.txt": "beta\n"})
check(open(os.path.join(files_dir, "notes.txt")).read() == "alpha\n" and os.path.isfile(os.path.join(files_dir, "sub", "b.txt")),
      "scenario files land in the cwd")
for bad in ("../escape.txt", "/tmp/escape.txt", "sub/../../escape.txt"):
    try:
        rec_mod.write_files(files_dir, {bad: "x"})
        check(False, f"a scenario file outside the cwd is refused: {bad}")
    except SystemExit:
        pass
check(not os.path.exists(os.path.join(tmp, "escape.txt")), "nothing is written outside the cwd")
r = run(RECORD, scenario, "--claude", STUB, "--sandbox", os.path.join(pwd.getpwuid(os.getuid()).pw_dir, ".claude"),
        "--out", os.path.join(tmp, "never.jsonl"), env=rec_env)
check(r.returncode == 2 and "apart from the real" in r.stderr and not os.path.exists(os.path.join(tmp, "never.jsonl")),
      f"record refuses the real config dir: {r.stderr}")
json.dump({"timeout": 1, "steps": [{"send": "prompt", "text": "hello"}, {"wait": {"type": "never"}}]}, open(scenario, "w"))
r = run(RECORD, scenario, "--claude", STUB, "--sandbox", rec_config, "--out", os.path.join(tmp, "never.jsonl"), env=rec_env)
check(r.returncode == 1 and "no line matching" in r.stderr, f"a wait that never matches fails: {r.stderr}")
check(os.listdir(rec_tmp) == [], f"record leaves no scratch behind: {os.listdir(rec_tmp)}")

# record's own fence: never the real claude under --claude, never the lane's sandbox as --sandbox.
part = "record-refusals"
lane_path = subprocess.run([os.path.join(checkout, "scripts", "real-claude.sh"), "path"], capture_output=True, text=True).stdout.strip()
never = os.path.join(tmp, "never.jsonl")
refusals = [("the lane's sandbox", ["--claude", STUB, "--sandbox", lane_path], "agents' sandbox")]
if real:
    refusals.append(("the real claude", ["--claude", real, "--sandbox", rec_config], "must not be the real claude"))
for what, args, said in refusals:
    r = run(RECORD, scenario, *args, "--out", never, env=rec_env)
    check(r.returncode == 2 and said in r.stderr and not os.path.exists(never), f"record refuses {what}: {r.stderr}")

# In a scratch lane (XDG_CONFIG_HOME) with a made-up claude on PATH: a claim this checkout holds is left alone, and a
# sandbox that is not logged in is refused, its claim released.
xdg = os.path.join(tmp, "xdg")
os.makedirs(os.path.join(xdg, "claude-code-manager", "agents", "claude"))
fake_bin = os.path.join(tmp, "fake-bin")
os.makedirs(fake_bin)
with open(os.path.join(fake_bin, "claude"), "w") as f:
    f.write('#!/bin/sh\nprintf \'{"loggedIn": false}\\n\'\n')
os.chmod(os.path.join(fake_bin, "claude"), 0o755)
no_claude = os.pathsep.join(d for d in os.environ["PATH"].split(os.pathsep) if not os.path.exists(os.path.join(d, "claude")))
lane_env = rec_env | {"XDG_CONFIG_HOME": xdg, "PATH": fake_bin + os.pathsep + no_claude}
LANE = os.path.join(checkout, "scripts", "real-claude.sh")
holder_file = os.path.join(xdg, "claude-code-manager", "agents", "holder")
r = run(LANE, "claim", "--pid", str(os.getpid()), env=lane_env)
check(r.returncode == 0, f"the scratch lane is claimed: {r.stderr}")
r = run(RECORD, "question", "--out", never, env=lane_env)
check(r.returncode == 2 and "already holds the lane" in r.stderr and os.path.exists(holder_file),
      f"a claim this checkout holds is refused and kept: {r.stderr}")
run(LANE, "release", env=lane_env)
r = run(RECORD, "question", "--out", never, env=lane_env)
check(r.returncode == 2 and "not logged in" in r.stderr and not os.path.exists(holder_file) and not os.path.exists(never),
      f"a sandbox not logged in is refused and the claim released: {r.stderr}")

# record stops the tap's whole process group: a child a plain kill of the leader would leave behind is gone.
marker = f"30.{os.getpid()}"
group = subprocess.Popen(["sh", "-c", f"sleep {marker} & wait"], start_new_session=True)
for _ in range(200):
    if subprocess.run(["pgrep", "-f", f"sleep {marker}"], capture_output=True).returncode == 0:
        break
    select.select([], [], [], 0.01)
rec_mod.stop_group(group)
check(subprocess.run(["pgrep", "-f", f"sleep {marker}"], capture_output=True).returncode == 1, "the group's child is gone")

if failures:
    raise SystemExit(f"fidelity_test: {len(failures)} failed")
print("fidelity_test: sdk-wire, sanitize, claude-tap, record: all passed")
PY
