#!/usr/bin/env bash
# The recording tools on scratch data: scripts/sdk-wire.sh on a made-up SDK package and its upgrade gate on a made-up
# corpus, scripts/sanitize on captures with
# planted personal data, scripts/claude-tap and scripts/record driving a small claude stand-in on a scratch config dir,
# then real captures replayed through claude-tap, record and sanitize into both consumers (scripts/wire-check), and
# wire-check's CLI-upgrade canary on the replayer.
set -euo pipefail

CHECKOUT="$(cd "$(dirname "$0")/../.." && pwd -P)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
SANITIZE="${SANITIZE:-$CHECKOUT/scripts/sanitize}"

for v in $(compgen -e); do
  if [[ "$v" == CLAUDE* ]]; then unset "$v"; fi
done

python3 -I - "$CHECKOUT" "$TMP" "$SANITIZE" <<'PY'
import atexit, json, os, pwd, subprocess, sys, threading
from concurrent.futures import ThreadPoolExecutor

checkout, tmp, sanitize = sys.argv[1:]
failures = []

# Pre-build wire-check's two consumer test binaries once in the background while the earlier Python/shell parts run,
# redirecting output to files so large cargo JSON output never stalls on a 64 KB pipe buffer.
_wire_builds = []
for _env_var, _match, _cwd, _argv in (
    ("CCM_WIRE_RENDERER_BIN",
     lambda a: "lib" in a["target"]["kind"] and a["profile"]["test"],
     checkout,
     ["cargo", "test", "-q", "-p", "claude-code-manager-core", "--lib", "--no-run", "--message-format=json"]),
    ("CCM_WIRE_TRANSLATOR_BIN",
     lambda a: a["target"]["name"] == "offline" and a["profile"]["test"],
     os.path.join(checkout, "client"),
     ["cargo", "test", "-q", "-p", "ccm-core", "-p", "ccm-ui", "--locked", "--test", "offline", "--no-run", "--message-format=json"]),
):
    _out_path = os.path.join(tmp, f"wire-build-{_env_var}.out")
    _err_path = os.path.join(tmp, f"wire-build-{_env_var}.err")
    with open(_out_path, "wb") as _out_f, open(_err_path, "wb") as _err_f:
        _proc = subprocess.Popen(_argv, cwd=_cwd, stdout=_out_f, stderr=_err_f)
    _wire_builds.append((_env_var, _match, _proc, _out_path))


def _cleanup_wire_builds():
    for _, _, proc, _ in _wire_builds:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


atexit.register(_cleanup_wire_builds)
_wire_lock = threading.Lock()
_wire_bins = None


def wire_env():
    global _wire_bins
    with _wire_lock:
        if _wire_bins is None:
            resolved = {}
            for env_var, match, proc, out_path in _wire_builds:
                proc.wait()
                if proc.returncode != 0:
                    continue
                with open(out_path, encoding="utf-8") as f:
                    for line in f:
                        try:
                            msg = json.loads(line)
                        except ValueError:
                            continue
                        if msg.get("reason") == "compiler-artifact" and msg.get("executable") and match(msg):
                            resolved[env_var] = msg["executable"]
            _wire_bins = resolved
        return _wire_bins


def check(cond, what):
    if not cond:
        failures.append(what)
        print(f"FAIL {part}: {what}", file=sys.stderr)


def run(*argv, env=None, **kw):
    return subprocess.run(argv, capture_output=True, text=True, env={**os.environ, **(env or {})}, **kw)


def module(name, path):
    """A script loaded as a module, to test a step of it alone."""
    import importlib.machinery, importlib.util
    sys.dont_write_bytecode = True
    loader = importlib.machinery.SourceFileLoader(name, path)
    m = importlib.util.module_from_spec(importlib.util.spec_from_loader(name, loader))
    loader.exec_module(m)
    return m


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

# --- sdk-wire.sh's upgrade gate on a made-up corpus ---
part = "claude-version"
corpus = os.path.join(tmp, "corpus")
os.makedirs(os.path.join(corpus, "scenarios"))


def recording(name, claude):
    with open(os.path.join(corpus, name + ".jsonl"), "w") as f:
        f.write(json.dumps({"t": 0, "meta": {"claude": claude}}) + "\n")


def gate(*flags):
    return run(os.path.join(checkout, "scripts", "sdk-wire.sh"), *flags, "--corpus", corpus, "--claude", "2.1.9")


open(os.path.join(corpus, "sdk-wire.txt"), "w").write("# @anthropic-ai/claude-agent-sdk 0.3.9, claude 2.1.9\n")
open(os.path.join(corpus, "corpus.txt"), "w").write("# classes\ncurrent fresh\nhistorical old\n")
recording("fresh", "2.1.9")
recording("old", "2.1.1")
open(os.path.join(corpus, "scenarios", "fresh.json"), "w").write("{}")
r = gate("--check")
check(r.returncode == 0 and "1 current recordings are for claude 2.1.9" in r.stdout and "claude 2.1.1: 1 recordings" in r.stdout,
      f"a current recording on the claude checked and a historical one on an older pass: {r.stdout} {r.stderr}")
recording("stray", "2.1.9")
r = gate("--structure")
check(r.returncode == 1 and "stray.jsonl is in no class" in r.stdout, f"an unclassified recording fails: {r.stdout}")
os.remove(os.path.join(corpus, "stray.jsonl"))
os.remove(os.path.join(corpus, "scenarios", "fresh.json"))
r = gate("--structure")
check(r.returncode == 1 and "current fresh: no recipe" in r.stdout, f"a current recording with no recipe fails: {r.stdout}")
open(os.path.join(corpus, "scenarios", "fresh.json"), "w").write("{}")
open(os.path.join(corpus, "corpus.txt"), "a").write("current gone\n")
open(os.path.join(corpus, "scenarios", "gone.json"), "w").write("{}")
r = gate("--check")
check(r.returncode == 1 and "current gone: no gone.jsonl" in r.stdout, f"a missing current recording fails: {r.stdout}")
open(os.path.join(corpus, "corpus.txt"), "w").write("current fresh\nhistorical old\n")
recording("fresh", "2.1.8")
r = gate("--structure")
check(r.returncode == 0, f"--structure holds no recording to a claude: {r.stdout} {r.stderr}")
r = gate("--check")
check(r.returncode == 1 and "fresh.jsonl: claude 2.1.8; installed: claude 2.1.9" in r.stdout and "re-record fresh" in r.stderr,
      f"a current recording on another claude fails the gate: {r.stdout} {r.stderr}")
recording("fresh", "2.1.9")
open(os.path.join(corpus, "fresh.jsonl"), "a").write('{"stdout": "cut short\n')
r = gate("--structure")
check(r.returncode == 1 and "current fresh.jsonl:" in r.stdout, f"a current recording with a line that is not JSON fails: {r.stdout}")
recording("fresh", "2.1.9")
open(os.path.join(corpus, "scenarios", "fresh.json"), "w").write("{")
r = gate("--structure")
check(r.returncode == 1 and "its recipe is not JSON" in r.stdout, f"a current recording whose recipe is not JSON fails: {r.stdout}")

# --- record-rpc refuses what names no recording before it runs anything ---
part = "record-rpc"
RECORD_RPC = os.path.join(checkout, "scripts", "record-rpc")
for argv, said in ((["resume-queued-0.175.0", "--out", os.path.join(tmp, "trace.json")], ".jsonl"), (["no-such-recipe"], "recipes:")):
    r = run(RECORD_RPC, *argv)
    check(r.returncode == 2 and said in r.stderr, f"record-rpc {argv} is refused: {r.returncode} {r.stderr}")

# --- wire-check on captures that are none, and on hostless title runs ---
part = "wire-check-captures"
WIRE_CHECK = os.path.join(checkout, "scripts", "wire-check")
titled = os.path.join(checkout, "client", "crates", "ccm-core", "tests", "fixtures", "claude-wire")
r = run(WIRE_CHECK, "/dev/null")
check(r.returncode == 1 and "an empty capture" in r.stderr, f"an empty capture fails: {r.stderr}")
cut = os.path.join(tmp, "cut.jsonl")
open(cut, "w").write(open(os.path.join(titled, "regenerate-title.jsonl")).read() + "{not json\n")
r = run(WIRE_CHECK, cut)
check(r.returncode == 1 and "not a capture" in r.stderr, f"a capture with a line that is not JSON fails: {r.stderr}")
r = run(WIRE_CHECK, os.path.join(titled, "regenerate-title.jsonl"), os.path.join(titled, "regenerate-title-signed-out.jsonl"))
check(r.returncode == 0 and r.stdout.count("its answers hold") == 2, f"the recorded title runs hold: {r.stdout} {r.stderr}")
titled_out = os.path.join(tmp, "titled-signed-out.jsonl")
open(titled_out, "w").write(open(os.path.join(titled, "regenerate-title-signed-out.jsonl")).read()
                            .replace('\\"title\\":null', '\\"title\\":\\"Made up\\"'))
check("Made up" in open(titled_out).read(), "the tampered capture names a title")
r = run(WIRE_CHECK, titled_out)
check(r.returncode == 1 and "signed out, yet titled 'Made up'" in r.stderr, f"a signed-out title run with a title fails: {r.stderr}")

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
SCOPES = ("9f1a2b3c4d5e", "264d05e766ec")
rate_limit = json.dumps({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed", "usageScopes": {"others": {
    s: {"utilization": 0.27, "resets_at": 1798030800, "at_limit": False} for s in SCOPES}}}}, separators=(",", ":"))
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
    {"t": 270, "stdout": rate_limit},
])
clean_out = os.path.join(tmp, "clean.out.jsonl")
r = run(sanitize, clean_in, clean_out, env=ENV)
check(r.returncode == 0, f"a capture whose personal data sits where the rules reach passes: {r.stderr}")
text = open(clean_out).read() if os.path.exists(clean_out) else ""
for kind, value in PLANTED.items():
    check(value.lower() not in text.lower(), f"the planted {kind} is gone")
check(dashed not in text, "the dashed project dir is gone")
lines = [json.loads(l) for l in text.splitlines()]
if len(lines) == 12:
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
    others = json.loads(lines[11]["stdout"])["rate_limit_info"]["usageScopes"]["others"]
    check(sorted(others) == ["000000000001", "000000000002"] and not any(s in text for s in SCOPES),
          f"rate-limit scope ids become distinct aliases: {others}")
else:
    check(False, f"12 lines out: {len(lines)}")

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
open(leak_out, "w").write("the good recording\n")
r = run(sanitize, leak_in, leak_out, env=ENV)
check(r.returncode == 1 and open(leak_out).read() == "the good recording\n" and not [n for n in os.listdir(tmp) if n.startswith(".leak.out")],
      "a failed check leaves the recording it would replace, and nothing beside it")
os.remove(leak_out)
san = module("sanitize_mod", sanitize)
for bad, why in [("", "empty"), ('{"t":1,"stdout":"x"}\n', "meta line"), ('{"meta":{}}\n{"t":1,"stdout":"x","stderr":"y"}\n', "one stream"),
                 ('{"meta":{}}\n{"t":1,"file":"x"}\n', "one stream")]:
    try:
        san.publish(bad, leak_out)
        check(False, f"a result not in the recording format is refused: {bad!r}")
    except SystemExit as e:
        check(why in str(e) and not os.path.exists(leak_out) and not [n for n in os.listdir(tmp) if n.startswith(".leak.out")],
              f"a result not in the recording format is never published: {e}")
# U+2028 and U+2029 are valid raw inside a JSON string, so they never end a row.
seps_in = os.path.join(tmp, "seps.jsonl")
capture(seps_in, [{"t": 1, "stdout": json.dumps({"type": "assistant", "text": "a\u2028b\u2029c"}, ensure_ascii=False)}])
r = run(sanitize, seps_in, leak_out, env=ENV)
check(r.returncode == 0 and os.path.exists(leak_out) and "a\u2028b\u2029c" in open(leak_out, encoding="utf-8").read(),
      f"line and paragraph separators inside a line publish: {r.stderr}")
if os.path.exists(leak_out):
    os.remove(leak_out)
# A signal mid-publish (here as the file is synced) ends the run with nothing published and nothing left beside OUT.
r = run(sys.executable, "-I", "-c", """import os, signal, sys
import importlib.machinery, importlib.util
sys.dont_write_bytecode = True
loader = importlib.machinery.SourceFileLoader("s", sys.argv[1])
m = importlib.util.module_from_spec(importlib.util.spec_from_loader("s", loader))
loader.exec_module(m)
m.exit_on_signals()
os.fsync = lambda fd: os.kill(os.getpid(), signal.SIGTERM)
m.publish('{"meta":{}}\\n{"t":1,"stdout":"x"}\\n', sys.argv[2])
""", sanitize, leak_out)
check(r.returncode == 128 + 15 and not os.path.exists(leak_out) and not [n for n in os.listdir(tmp) if n.startswith(".leak.out")],
      f"a SIGTERM mid-publish leaves nothing: {r.returncode} {r.stderr[-300:]} {[n for n in os.listdir(tmp) if n.startswith('.leak')]}")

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
acct_cases = [
    ("organization", "billed to Plantedco Holdings", {}),
    ("email", "mail acct@planted.example", {}),
    ("name", "signed Janet", {}),
    ("name", "PLANTEDOE wrote", {}),
    ("hostname", "on pl-host-7.local", {"SANITIZE_HOSTS": "pl-host-7.local"}),
]


def _run_acct(idx_case):
    idx, (what, text, extra) = idx_case
    acct_in = os.path.join(tmp, f"account-{idx}.jsonl")
    capture(acct_in, [{"t": 1, "stderr": text}])
    r = run(sanitize, "--config", account_dir, acct_in, os.path.join(tmp, f"account-{idx}.out.jsonl"), env=ENV | extra)
    return what, text, r


with ThreadPoolExecutor(max_workers=len(acct_cases)) as ex:
    for what, text, r in ex.map(_run_acct, enumerate(acct_cases)):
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
with ThreadPoolExecutor(max_workers=2) as ex:
    trim_res = list(ex.map(
        lambda keep: (keep, os.path.join(tmp, f"trim-{keep}.out.jsonl"),
                      run(sanitize, *(["--keep-init-lists"] if keep else []), trim_in, os.path.join(tmp, f"trim-{keep}.out.jsonl"), env=ENV)),
        (False, True),
    ))
for keep, trim_out, r in trim_res:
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
import re, select, shutil, signal, uuid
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

# The snapshot is taken before the program starts: a line it writes at once is this run's even when it lands before
# the tap first looks, and a resumed session's earlier lines are not.
tap_mod = module("tap_mod", TAP)
early_sid = str(uuid.uuid4())
early_project = os.path.join(config, "projects", "-early")
os.makedirs(os.path.join(early_project, early_sid, "subagents"))
early_file = os.path.join(early_project, early_sid + ".jsonl")
open(early_file, "w").write('{"resumed":1}\n')
os.environ["CLAUDE_CONFIG_DIR"] = config
try:
    early = tap_mod.Tap(["--resume", early_sid], os.path.join(tmp, "early.jsonl"))
    early.snapshot()
    with open(early_file, "a") as f:
        f.write('{"first":1}\n')
    open(os.path.join(early_project, early_sid, "subagents", "agent-a.jsonl"), "w").write('{"sub":1}\n')
    early.scan()
    early.flush_held()
    early.out.close()
finally:
    del os.environ["CLAUDE_CONFIG_DIR"]
recs, by = capture_of(os.path.join(tmp, "early.jsonl"))
check(by("file") == ['{"first":1}', '{"sub":1}'], f"a first write before the first look is recorded, earlier lines are not: {by('file')}")
# A link out of the config dir names someone else's files: a linked project dir, and a linked session file in a
# project dir of its own, are never read.
elsewhere = os.path.join(tmp, "elsewhere")
os.makedirs(elsewhere)
linked_sid = str(uuid.uuid4())
open(os.path.join(elsewhere, linked_sid + ".jsonl"), "w").write("")
os.symlink(elsewhere, os.path.join(config, "projects", "-linked"))
os.makedirs(os.path.join(config, "projects", "-own"))
os.symlink(os.path.join(elsewhere, linked_sid + ".jsonl"), os.path.join(config, "projects", "-own", linked_sid + ".jsonl"))
os.environ["CLAUDE_CONFIG_DIR"] = config
try:
    linked = tap_mod.Tap(["--session-id", linked_sid], os.path.join(tmp, "linked.jsonl"))
    linked.snapshot()
    with open(os.path.join(elsewhere, linked_sid + ".jsonl"), "a") as f:
        f.write('{"outside":1}\n')
    linked.scan()
    linked.flush_held()
    linked.out.close()
finally:
    del os.environ["CLAUDE_CONFIG_DIR"]
    os.remove(os.path.join(config, "projects", "-linked"))
recs, by = capture_of(os.path.join(tmp, "linked.jsonl"))
check(by("file") == [], f"files reached through a link out of the config dir are not read: {by('file')}")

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
    # A signed-out recording's fence holds before claude runs: a config dir holding a sign-in is never signed out.
    signed = os.path.join(tmp, "signed-in-config")
    os.makedirs(signed, exist_ok=True)
    open(os.path.join(signed, ".credentials.json"), "w").write("{}")
    cases.append(("the real claude signed out on a signed-in config dir",
                  base_env | {"CM_TAP_BIN": real, "CM_TAP_SIGNED_OUT": "1", "CLAUDE_CONFIG_DIR": signed}, work, "no sign-in"))
    fresh = os.path.join(tmp, "fresh-config")
    os.makedirs(fresh, exist_ok=True)
    cases.append(("the real claude signed out beside a sign-in token", base_env | {
        "CM_TAP_BIN": real, "CM_TAP_SIGNED_OUT": "1", "CLAUDE_CONFIG_DIR": fresh, "CLAUDE_CODE_OAUTH_TOKEN": "planted"}, work, "no sign-in"))
# Signed out is checked whatever the program, so a PATH that makes claude look like a stand-in skips nothing.
used = os.path.join(tmp, "used-config")
os.makedirs(used, exist_ok=True)
open(os.path.join(used, ".claude.json"), "w").write("{}")
cases.append(("a stand-in signed out on a used config dir",
              base_env | {"CM_TAP_BIN": STUB, "CM_TAP_SIGNED_OUT": "1", "CLAUDE_CONFIG_DIR": used}, work, "fresh, empty"))
def _run_tap_refusal(idx_case):
    idx, (what, env, cwd, said) = idx_case
    out_path = os.path.join(tmp, f"refused-{idx}.jsonl")
    r = run(TAP, "-p", "--session-id", str(uuid.uuid4()), env=env | {"CM_TAP_OUT": out_path}, cwd=cwd, input="")
    return what, said, out_path, r


with ThreadPoolExecutor(max_workers=min(len(cases), 8)) as ex:
    for what, said, out_path, r in ex.map(_run_tap_refusal, enumerate(cases)):
        check(r.returncode == 2 and said in r.stderr and not os.path.exists(out_path), f"{what} is refused: {r.returncode} {r.stderr}")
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
signed_out = os.path.join(tmp, "signed-out-with-key.json")
json.dump({"signed_out": True, "env": {"ANTHROPIC_API_KEY": "planted"}, "steps": []}, open(signed_out, "w"))
scenario = os.path.join(tmp, "ask-then-stop.json")
json.dump({"files": {"notes.txt": "alpha\\n"}, "steps": [
    {"send": "request", "request": {"subtype": "set_model", "model": "haiku"}},
    {"send": "prompt", "text": "hello", "id": "first"},
    {"wait": {"type": "assistant", "message.content.0.type": "text"}},
    {"wait": {"type": "command_lifecycle", "command_uuid": "{uuid:first}", "state": "completed"}},
    {"wait": {"type": "never"}, "optional": True, "timeout": 0.15},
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
wait_never_sc = os.path.join(tmp, "wait-never.json")
json.dump({"timeout": 5, "steps": [{"send": "prompt", "text": "hello"}, {"wait": {"type": "never"}, "timeout": 0.15}]}, open(wait_never_sc, "w"))
stage_fail_sc = os.path.join(tmp, "stage-fail.json")
json.dump({"files": {"../escape.txt": "x"}, "steps": []}, open(stage_fail_sc, "w"))

with ThreadPoolExecutor(max_workers=6) as ex:
    f_signed_out = ex.submit(run, RECORD, signed_out, "--out", os.path.join(tmp, "never-so.jsonl"))
    f_ask = ex.submit(run, RECORD, scenario, "--claude", STUB, "--sandbox", rec_config, "--out", rec_out, env=rec_env)
    f_accept = ex.submit(run, RECORD, accept_sc, "--claude", STUB, "--sandbox", rec_config, "--out", accept_out, env=rec_env)
    f_real_cfg = ex.submit(run, RECORD, scenario, "--claude", STUB, "--sandbox",
                           os.path.join(pwd.getpwuid(os.getuid()).pw_dir, ".claude"),
                           "--out", os.path.join(tmp, "never-real.jsonl"), env=rec_env)
    f_wait_never = ex.submit(run, RECORD, wait_never_sc, "--claude", STUB, "--sandbox", rec_config,
                             "--out", os.path.join(tmp, "never-wait.jsonl"), env=rec_env)
    f_stage_fail = ex.submit(run, RECORD, stage_fail_sc, "--claude", STUB, "--sandbox", rec_config,
                             "--out", os.path.join(tmp, "never-stage.jsonl"), env=rec_env)

r = f_signed_out.result()
check(r.returncode != 0 and "ANTHROPIC_API_KEY" in r.stderr and not os.path.exists(os.path.join(tmp, "never-so.jsonl")),
      f"a signed-out recipe setting a credential is refused before anything runs: {r.returncode} {r.stderr}")
r = f_ask.result()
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
files = [json.loads(l) for l in by("file")]
rec_sid = meta.get("args", [""])[-1]
written = [l for d in os.listdir(os.path.join(rec_config, "projects")) for f in [os.path.join(rec_config, "projects", d, rec_sid + ".jsonl")]
           if os.path.exists(f) for l in open(f).read().splitlines()]
check(len(written) >= 5 and len(files) == len(written) and all(l["cwd"] == "/work" for l in files) and "rec-config" not in open(rec_out).read(),
      f"every session-file line is recorded, through the sanitizer: {len(files)} of {len(written)}")

# accept_all answers every request still pending; a wait with accept_requests answers each one it reads.
r = f_accept.result()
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
import urllib.request, urllib.error
rec_mod = module("record_mod", RECORD)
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
r = f_real_cfg.result()
check(r.returncode == 2 and "apart from the real" in r.stderr and not os.path.exists(os.path.join(tmp, "never-real.jsonl")),
      f"record refuses the real config dir: {r.stderr}")
r = f_wait_never.result()
check(r.returncode == 1 and "no line matching" in r.stderr, f"a wait that never matches fails: {r.stderr}")
r = f_stage_fail.result()
check(r.returncode == 2 and "inside the cwd" in r.stderr, f"a scenario that fails to stage is refused: {r.stderr}")
check(os.listdir(rec_tmp) == [], f"record leaves no scratch behind: {os.listdir(rec_tmp)}")

# record's own fence: never the real claude under --claude, never the lane's sandbox as --sandbox.
part = "record-refusals"
# Asked under record's own HOME: the user's lane is a different path there, which the fence would let the stand-in write to.
lane_path = run(os.path.join(checkout, "scripts", "real-claude.sh"), "path", env=rec_env).stdout.strip()
never = os.path.join(tmp, "never.jsonl")
refusals = [("the lane's sandbox", ["--claude", STUB, "--sandbox", lane_path], "agents' sandbox")]
if real:
    refusals.append(("the real claude", ["--claude", real, "--sandbox", rec_config], "must not be the real claude"))
with ThreadPoolExecutor(max_workers=len(refusals)) as ex:
    ref_res = list(ex.map(
        lambda idx_item: (idx_item[1][0], idx_item[1][2], os.path.join(tmp, f"never-ref-{idx_item[0]}.jsonl"),
                          run(RECORD, scenario, *idx_item[1][1], "--out", os.path.join(tmp, f"never-ref-{idx_item[0]}.jsonl"), env=rec_env)),
        enumerate(refusals),
    ))
for what, said, out_path, r in ref_res:
    check(r.returncode == 2 and said in r.stderr and not os.path.exists(out_path), f"record refuses {what}: {r.stderr}")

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

# A lane whose sandbox links to the real root (here a stand-in home's .claude) is refused before `status` runs claude
# on it or `claim` writes its settings.json there.
import contextlib, io
fake_home = os.path.join(tmp, "fake-home")
fake_root = os.path.join(fake_home, ".claude")
os.makedirs(fake_root)
link_xdg = os.path.join(tmp, "xdg-link")
os.makedirs(os.path.join(link_xdg, "claude-code-manager", "agents"))
os.symlink(fake_root, os.path.join(link_xdg, "claude-code-manager", "agents", "claude"))
probed = os.path.join(tmp, "probed")
probe_bin = os.path.join(tmp, "probe-bin")
os.makedirs(probe_bin)
with open(os.path.join(probe_bin, "claude"), "w") as f:
    f.write(f"#!/bin/sh\ntouch '{probed}'\nprintf '{{\"loggedIn\": true}}\\n'\n")
os.chmod(os.path.join(probe_bin, "claude"), 0o755)
saved_env, saved_home, said = dict(os.environ), rec_mod.TAP.real_home, io.StringIO()
os.environ.update({"XDG_CONFIG_HOME": link_xdg, "PATH": probe_bin + os.pathsep + no_claude})
rec_mod.TAP.real_home = lambda: fake_home
try:
    with contextlib.redirect_stderr(said):
        rec_mod.main(["question", "--out", never])
    code = 0
except SystemExit as e:
    code = e.code
finally:
    os.environ.clear()
    os.environ.update(saved_env)
    rec_mod.TAP.real_home = saved_home
check(code == 2 and "apart from the real ~/.claude" in said.getvalue() and not os.path.exists(probed)
      and os.listdir(fake_root) == [] and not os.path.exists(os.path.join(link_xdg, "claude-code-manager", "agents", "holder")),
      f"a lane linked to the real root is refused untouched: {code} {said.getvalue()} {os.listdir(fake_root)} {os.path.exists(probed)}")

# record stops the tap's whole process group: a child a plain kill of the leader would leave behind is gone.
marker = f"30.{os.getpid()}"
group = subprocess.Popen(["sh", "-c", f"sleep {marker} & wait"], start_new_session=True)
for _ in range(200):
    if subprocess.run(["pgrep", "-f", f"sleep {marker}"], capture_output=True).returncode == 0:
        break
    select.select([], [], [], 0.01)
rec_mod.stop_group(group)
check(subprocess.run(["pgrep", "-f", f"sleep {marker}"], capture_output=True).returncode == 1, "the group's child is gone")

# --- the pipeline on real captures: claude-tap, record and sanitize, then both consumers (scripts/wire-check) ---
part = "pipeline"
CORPUS = os.path.join(checkout, "client", "crates", "ccm-core", "tests", "fixtures", "claude-wire")
# Plays a capture back as the real claude wrote it: each stdin row reads a line of the same type and subtype or exits 1
# (the ids the recorder chose there stand in for the recorded ones from then on), each stdout and stderr row is printed and each file row appended under the
# project dir, with the sanitizer's /work and /config this run's own paths. Once stdin ends it exits CM_REPLAY_EXIT,
# leaving a `sleep CM_REPLAY_LINGER` that holds its stdout open if that is set.
REPLAY = os.path.join(tmp, "stand-in", "replay-claude")
with open(REPLAY, "w") as f:
    f.write("""#!/usr/bin/env python3
import json, os, re, sys
UUID = re.compile(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}")
rows = [json.loads(l) for l in open(os.environ["CM_REPLAY"])]
recorded = rows[0]["meta"]["args"]
ids = {recorded[recorded.index("--session-id") + 1]: sys.argv[sys.argv.index("--session-id") + 1]}
cwd, config = os.getcwd(), os.environ["CLAUDE_CONFIG_DIR"]
project = os.path.join(config, "projects", re.sub(r"[^A-Za-z0-9]", "-", cwd))
places = [(r"/work", cwd), (r"-work", re.sub(r"[^A-Za-z0-9]", "-", cwd)), (r"/config", config)]

def real(s):
    for k, v in ids.items():
        s = s.replace(k, v)
    for k, v in places:
        s = re.sub(r"(?<![\\w-])" + k + r"(?![\\w])", lambda m: v, s)
    return s

def learn(a, b):
    if isinstance(a, dict) and isinstance(b, dict):
        for k in a.keys() & b.keys():
            learn(a[k], b[k])
    elif isinstance(a, list) and isinstance(b, list):
        for x, y in zip(a, b):
            learn(x, y)
    elif isinstance(a, str) and isinstance(b, str) and a != b and UUID.fullmatch(a):
        ids[a] = b

for row in rows[1:]:
    if "stdin" in row:
        line = sys.stdin.readline()
        if line.strip():
            want, got = json.loads(row["stdin"]), json.loads(line)
            kind = lambda v: (v.get("type"), (v.get("request") or v.get("response") or {}).get("subtype"))
            if kind(got) != kind(want):
                sys.exit(f"replay-claude: read {kind(got)} where the capture has {kind(want)}")
            learn(want, got)
    elif "file" in row:
        path = os.path.join(project, real(row["path"]))
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "a") as f:
            f.write(real(row["file"]) + "\\n")
    else:
        print(real(row.get("stdout") or row["stderr"]), file=sys.stdout if "stdout" in row else sys.stderr, flush=True)
sys.stdin.read()
if os.environ.get("CM_REPLAY_LINGER"):
    import subprocess
    subprocess.Popen(["sleep", os.environ["CM_REPLAY_LINGER"]])
sys.exit(int(os.environ.get("CM_REPLAY_EXIT", "0")))
""")
os.chmod(REPLAY, 0o755)


UUID = re.compile(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}")


def rows_of(path):
    return [json.loads(l) for l in open(path) if l.strip()]


def scenario_of(name, out, trace, env, timeout):
    """The capture's own scenario replaying trace, each wait's timeout short since a replay answers at once."""
    sc = json.load(open(os.path.join(CORPUS, "scenarios", name + ".json")))
    sc["timeout"] = timeout
    sc["env"] = sc.get("env", {}) | {"CM_REPLAY": trace} | env
    for step in sc.get("steps", []):
        if "timeout" in step:
            step["timeout"] = min(step["timeout"], 3)
    json.dump(sc, open(out, "w"))
    return out


def replay_scenario(name, rows, where, stand_in=None, timeout=10, steps=None):
    """rows (a capture's) written beside the capture's own scenario that replays them, its steps edited by steps if
    given, in where: the scenario's path."""
    os.makedirs(where, exist_ok=True)
    trace = os.path.join(where, f"{name}.trace.jsonl")
    with open(trace, "w") as f:
        f.writelines(json.dumps(r, ensure_ascii=False) + "\n" for r in rows)
    sc = scenario_of(name, os.path.join(where, f"{name}.json"), trace, stand_in or {}, timeout)
    if steps:
        edited = json.load(open(sc))
        edited["steps"] = steps(edited["steps"])
        json.dump(edited, open(sc, "w"))
    return sc


def replayed(name, want, out=None, stand_in=None, timeout=10, env=None, steps=None, where=None):
    """want played through claude-tap, record and sanitize (env added to its own): the record result and the rows it
    wrote."""
    out = out or os.path.join(tmp, f"replayed-{name}.jsonl")
    sc = replay_scenario(name, want, where or os.path.join(tmp, "replays"), stand_in, timeout, steps)
    r = run(RECORD, sc, "--claude", REPLAY, "--sandbox", rec_config, "--out", out, env=rec_env | (env or {}))
    return r, (rows_of(out) if r.returncode == 0 and os.path.exists(out) else [])


def same_capture(got, want):
    """Where got, a fresh capture, differs from want stream by stream, once the ids the recorder chose are want's."""
    ids = {}

    def learn(a, b):
        if isinstance(a, dict) and isinstance(b, dict):
            for k in a.keys() & b.keys():
                learn(a[k], b[k])
        elif isinstance(a, list) and isinstance(b, list):
            for x, y in zip(a, b):
                learn(x, y)
        elif isinstance(a, str) and isinstance(b, str) and a != b and UUID.fullmatch(b):
            ids[b] = a

    learn(want[0]["meta"]["args"], got[0]["meta"]["args"])
    for a, b in zip([json.loads(r["stdin"]) for r in want if "stdin" in r], [json.loads(r["stdin"]) for r in got if "stdin" in r]):
        learn(a, b)

    def theirs(s):
        for k, v in ids.items():
            s = s.replace(k, v)
        return s

    diffs = []
    if got[0]["meta"].get("claude") != want[0]["meta"].get("claude"):
        diffs.append(f"meta.claude {got[0]['meta'].get('claude')} != {want[0]['meta'].get('claude')}")
    for stream in ("stdin", "stdout", "stderr", "file"):
        g = [(theirs(r.get("path", "")), theirs(r[stream])) for r in got if stream in r]
        w = [(r.get("path", ""), r[stream]) for r in want if stream in r]
        if sorted(g, key=lambda x: x[0]) != sorted(w, key=lambda x: x[0]) or [x for x in g if not x[0]] != [x for x in w if not x[0]]:
            at = next((i for i, (x, y) in enumerate(zip(g, w)) if x != y), min(len(g), len(w)))
            diffs.append(f"{stream}: {len(g)} rows for {len(w)}, first difference at {at}: "
                         f"{(g[at:at + 1] or [''])[0]!r:.300} != {(w[at:at + 1] or [''])[0]!r:.300}")
    return diffs


def interleaved(rows):
    """Whether the file was read as the run went: stdout goes on after a file row, and with several stdin rows, which gate
    the run, file rows lie in three stretches between them. How finely the two mix within one is the machine's."""
    kinds = "".join({"stdin": "I", "stdout": "o", "file": "F"}[k] for r in rows for k in ("stdin", "stdout", "file") if k in r)
    stretches = sum("F" in part for part in kinds.split("I"))
    return "o" in kinds.partition("F")[2] and (stretches >= 3 or kinds.count("I") < 6)


WIRE_CHECK = os.path.join(checkout, "scripts", "wire-check")
# An interrupt cutting a streamed reply, and every control request Claude refuses or answers (with a subagent's file
# beside the session's): each comes back as recorded, its file and stdout rows interleaved, and both consumers read it.
want = rows_of(os.path.join(CORPUS, "turn-interrupt-text.jsonl"))
back = {}
swap = lambda steps: [dict(x, send="line", line={"type": "control_request", "request_id": "rec-2", "request": {"subtype": "not_an_interrupt"}})
                      if x.get("send") == "interrupt" else x for x in steps]


_pipe_wire_env = wire_env()


def _run_pipeline(name):
    trace = rows_of(os.path.join(CORPUS, f"{name}.jsonl"))
    out_path = os.path.join(tmp, f"replayed-{name}.jsonl")
    r, got = replayed(name, trace, out=out_path, where=os.path.join(tmp, f"replays-{name}"))
    wc = run(WIRE_CHECK, out_path, env=_pipe_wire_env) if (r.returncode == 0 and got) else None
    return name, trace, r, got, wc


with ThreadPoolExecutor(max_workers=3) as ex:
    f_pipes = [ex.submit(_run_pipeline, name) for name in ("turn-interrupt-text", "control")]
    f_swap = ex.submit(replayed, "turn-interrupt-text", want, out=os.path.join(tmp, "never-swap.jsonl"),
                       steps=swap, where=os.path.join(tmp, "replays-swap"))
    for fut in f_pipes:
        name, trace, r, got, wc = fut.result()
        back[name] = (r, got)
        check(r.returncode == 0, f"{name} replays through record: {r.stdout} {r.stderr[-500:]}")
        if not got:
            continue
        check(same_capture(got, trace) == [], f"{name}: tap, record and sanitize give the capture back: {same_capture(got, trace)}")
        files = [x for x in got if "file" in x]
        check(len(files) == sum("file" in x for x in trace) > 20 and interleaved(got),
              f"{name}: the session file's rows, interleaved with stdout: {len(files)} rows")
        check(wc.returncode == 0, f"{name}: the renderer and the translator read what record wrote: {wc.stdout} {wc.stderr}")
    r_swap, _ = f_swap.result()
refused = [json.loads(x["stdout"])["response"] for x in back["control"][1] if '"subtype":"error"' in x.get("stdout", "")]
check([x["error"] for x in refused] == ["Unsupported control request subtype: no_such_thing", "Model 'no-such-model-xyz' not found"]
      if len(refused) == 2 else False, f"the refusals come through: {refused}")
# The replay holds the recorder to what the capture sent: a request of another subtype in place of the interrupt fails
# the run, and a string that is not an id differing from the capture is a difference, never a substitution.
check(r_swap.returncode == 1 and "not_an_interrupt" in r_swap.stderr and not os.path.exists(os.path.join(tmp, "never-swap.jsonl")),
      f"an interrupt sent as another request fails the replay: {r_swap.returncode} {r_swap.stderr[-300:]}")
got = back["turn-interrupt-text"][1]
altered = [dict(x, stdin=x["stdin"].replace('"subtype":"interrupt"', '"subtype":"not_an_interrupt"')) if "stdin" in x else x for x in got]
check(altered != got and any(d.startswith("stdin:") for d in same_capture(altered, want)), "a request's other subtype is a difference")

part = "record-failures"
# A run that ends otherwise than its scenario says writes nothing: the recording it would replace stays as it was,
# and nothing is left beside it. A program that leaves stdout held open meets the scenario's one timeout, and record
# stops whatever holds it.
import time
fixtures = os.path.join(tmp, "fixtures")
fixtures_linger = os.path.join(tmp, "fixtures-linger")
os.makedirs(fixtures)
os.makedirs(fixtures_linger)
good = os.path.join(fixtures, "turn-interrupt-text.jsonl")
good_linger = os.path.join(fixtures_linger, "turn-interrupt-text.jsonl")
shutil.copy(os.path.join(CORPUS, "turn-interrupt-text.jsonl"), good)
shutil.copy(os.path.join(CORPUS, "turn-interrupt-text.jsonl"), good_linger)
kept = open(good, "rb").read()
linger = f"600.{os.getpid()}"


def with_text(rows, deltas, settled):
    """rows with turn-interrupt-text's reply streamed as deltas (in place of its first two) and settled as settled."""
    recorded = ["Rivers are", " among the oldest features"]
    out = []
    for r in rows:
        r = dict(r)
        for stream in ("stdout", "file"):
            if stream in r and '"text_delta"' in r[stream]:
                v = json.loads(r[stream])
                d = v["event"]["delta"]
                if d.get("text") in recorded:
                    d["text"] = deltas[recorded.index(d["text"])]
                    r[stream] = json.dumps(v, separators=(",", ":"), ensure_ascii=False)
            if stream in r:
                r[stream] = r[stream].replace("Rivers are among the oldest features on", settled)
        out.append(r)
    return out


def planted(rows, *values):
    """rows as the CLI would print them for the planted account: each placeholder its real value."""
    out = []
    for r in rows:
        r = dict(r)
        for stream in ("stdout", "file"):
            if stream in r:
                for placeholder, value in values:
                    r[stream] = r[stream].replace(placeholder, value)
                if stream == "stdout" and '"claude_code_version"' in r[stream] and '"control_response"' in r[stream]:
                    v = json.loads(r[stream])
                    v["response"]["response"]["account"]["email"] = EMAIL
                    r[stream] = json.dumps(v, separators=(",", ":"), ensure_ascii=False)
        out.append(r)
    return out


placeholder = with_text(want, ["Rivers are /home/user", "/rivers among the oldest features"],
                        "Rivers are /home/user/rivers among the oldest features on")
live = planted(with_text(want, ["Rivers are " + HOME[:9], HOME[9:] + "/rivers among the oldest features"],
                         f"Rivers are {HOME}/rivers among the oldest features on"),
               ("user@example.com", EMAIL))
split_name = planted(with_text(want, ["Rivers are Jane Plan", "tedoe among the oldest features"],
                               "Rivers are Jane Plantedoe among the oldest features on"))
fixtures_split = os.path.join(tmp, "fixtures-split")
split_tmp = os.path.join(tmp, "split-tmp")
os.makedirs(fixtures_split)
os.makedirs(split_tmp)
good_split = os.path.join(fixtures_split, "turn-interrupt-text.jsonl")
shutil.copy(os.path.join(CORPUS, "turn-interrupt-text.jsonl"), good_split)

began = time.monotonic()
with ThreadPoolExecutor(max_workers=4) as ex:
    f_exit3 = ex.submit(replayed, "turn-interrupt-text", want, out=good, stand_in={"CM_REPLAY_EXIT": "3"},
                        where=os.path.join(tmp, "replays-exit3"))
    f_linger = ex.submit(replayed, "turn-interrupt-text", want, out=good_linger, stand_in={"CM_REPLAY_LINGER": linger},
                         timeout=0.5, where=os.path.join(tmp, "replays-linger"))
    f_live = ex.submit(replayed, "turn-interrupt-text", live, out=os.path.join(tmp, "replayed-live.jsonl"),
                       env=ENV, where=os.path.join(tmp, "replays-live"))
    # A sanitize failure keeps its capture scratch on purpose, so give split_name its own TMPDIR apart from rec_tmp.
    f_split = ex.submit(replayed, "turn-interrupt-text", split_name, out=good_split, env=ENV | {"TMPDIR": split_tmp},
                        where=os.path.join(tmp, "replays-split"))
    r_exit3, _ = f_exit3.result()
    r_linger, _ = f_linger.result()
    took = time.monotonic() - began
    r_live, got_live = f_live.result()
    r_split, _ = f_split.result()

check(r_exit3.returncode == 1 and "exited 3, not the scenario's 0" in r_exit3.stderr and open(good, "rb").read() == kept
      and os.listdir(fixtures) == ["turn-interrupt-text.jsonl"], f"a late failure keeps the recording: {r_exit3.returncode} {r_exit3.stderr[-300:]}")
check(r_linger.returncode == 1 and "did not end within 0.5 s" in r_linger.stderr and took < 20 and open(good_linger, "rb").read() == kept
      and os.listdir(fixtures_linger) == ["turn-interrupt-text.jsonl"], f"a held stdout meets the timeout: {r_linger.returncode} {took:.1f} s {r_linger.stderr[-300:]}")
check(subprocess.run(["pgrep", "-f", f"sleep {linger}"], capture_output=True).returncode == 1, "what held stdout is stopped")
check(os.listdir(rec_tmp) == [], f"failed runs leave no scratch behind: {os.listdir(rec_tmp)}")

part = "planted"
# The account's real values, as a live run prints them: its email in the initialize answer and the session file, and
# the home directory split across a streamed reply's deltas. The sanitizer gives back the recorded placeholders.
streamed = [json.loads(r["stdout"])["event"]["delta"]["text"] for r in live if '"text_delta"' in r.get("stdout", "")]
check(sum(EMAIL in json.dumps(r) for r in live) >= 2 and HOME in "".join(streamed) and not any(HOME in t for t in streamed),
      f"the planted trace holds the email, and the home split across deltas: {streamed}")
check(r_live.returncode == 0, f"planted values in reach pass: {r_live.stderr[-500:]}")
if got_live:
    check(same_capture(got_live, placeholder) == [], f"the planted values become the placeholders: {same_capture(got_live, placeholder)}")
    text = json.dumps(got_live).lower()
    check(not any(v.lower() in text for v in (HOME, EMAIL, dashed)), "no planted value is left")

# A name split across the deltas is not in the sanitizer's reach: record writes nothing and the recording stays.
check(r_split.returncode == 1 and "name in the deltas" in r_split.stderr and NAME.lower() not in r_split.stderr.lower()
      and open(good_split, "rb").read() == kept and os.listdir(fixtures_split) == ["turn-interrupt-text.jsonl"],
      f"a name split across deltas fails and keeps the recording: {r_split.returncode} {r_split.stderr[-300:]}")

# The CLI-upgrade canary on a stand-in: record into scratch, both consumers, envelopes beside sdk-wire.txt and the
# corpus. An envelope neither knows fails it.
part = "canary"
canary = os.path.join(tmp, "canary")
_we = wire_env()


def interrupt_canary(rows, code, sub="default"):
    where = os.path.join(canary, sub)
    sc = replay_scenario("turn-interrupt-text", rows, where, {"CM_REPLAY_EXIT": str(code)})
    return run(WIRE_CHECK, "--record", "--claude", REPLAY, "--sandbox", rec_config, sc,
               env=rec_env | _we | {"HOME": os.environ["HOME"]})


def with_result(**fields):
    return [dict(row, stdout=json.dumps(json.loads(row["stdout"]) | fields)) if '"type":"result"' in row.get("stdout", "")
            else row for row in want]


check(not rec_mod.text_interrupted(with_result(terminal_reason=None)), "the diagnostic alone cannot identify an aborted stream")
check(not rec_mod.text_interrupted(with_result(errors=["connection failed"])), "an abort cannot hide an execution error")
check(not rec_mod.text_interrupted(row for row in want if '"type":"control_response"' not in row.get("stdout", "")),
      "the interrupt must be acknowledged")
check(not rec_mod.text_interrupted(want + want), "the canary must have exactly one result")
check(rec_mod.text_interrupted([{"t": 0, "stdout": "null"}, {"t": 0, "stdout": ""}] + want),
      "skip non-object and non-JSON stdout frames when checking the interrupt")

# A failed call can race the interrupt. Even a successful control_response cannot make that a Stop.
failed = with_result(terminal_reason="api_error", api_error_status=500, errors=["API Error: 500 Internal server error"])
failed = [row for row in failed if "[Request interrupted by user]" not in row.get("stdout", "")]

changed = [dict(x) for x in want]
at = next(i for i, x in enumerate(changed) if '"subtype":"session_state_changed","state":"idle"' in x.get("stdout", ""))
changed.insert(at, {"t": changed[at]["t"], "stdout": '{"type":"system","subtype":"brand_new_notice","session_id":"x"}'})
changed = [dict(x, stdout=x["stdout"].replace('"stop_reason":null,', "")) if '"type":"result"' in x.get("stdout", "")
           else x for x in changed]

sc_path_dir = os.path.join(canary, "path")
sc = replay_scenario("turn-interrupt-text", want, sc_path_dir)

# Run independent canary scenarios in parallel; each uses its own subdirectory under canary/.
with ThreadPoolExecutor(max_workers=8) as ex:
    f_ok0 = ex.submit(interrupt_canary, want, 0, "ok0")
    f_ok1 = ex.submit(interrupt_canary, want, 1, "ok1")
    f_fail0 = ex.submit(interrupt_canary, failed, 0, "fail0")
    f_fail1 = ex.submit(interrupt_canary, failed, 1, "fail1")
    f_changed = ex.submit(interrupt_canary, changed, 0, "changed")
    f_given_json = ex.submit(run, WIRE_CHECK, "--record", "--claude", REPLAY, "--sandbox", rec_config, sc,
                             env=rec_env | _we | {"HOME": os.environ["HOME"]})
    f_given_stem = ex.submit(run, WIRE_CHECK, "--record", "--claude", REPLAY, "--sandbox", rec_config, sc.removesuffix(".json"),
                             env=rec_env | _we | {"HOME": os.environ["HOME"]})
    # Outside the canary the recipe's exit still protects the checked-in recording.
    f_outside = ex.submit(replayed, "turn-interrupt-text", want, out=good, stand_in={"CM_REPLAY_EXIT": "1"})

# The 2.1.332 fixture and 2.1.345 share the interrupt result. Claude can exit 1 after acknowledging the Stop.
r = f_ok0.result()
check(r.returncode == 0 and "turn-interrupt-text: recorded claude 2.1.332" in r.stdout and "renderer and translator ok" in r.stdout
      and "no longer printed" not in r.stdout and "field" not in r.stdout, f"a capture like the corpus's passes: {r.stdout} {r.stderr[-500:]}")
r = f_ok1.result()
check(r.returncode == 0 and "(exit 1)" in r.stdout and "renderer and translator ok" in r.stdout,
      f"an acknowledged text interrupt with exit 1 must reach both consumers: {r.stdout} {r.stderr[-500:]}")
r, _ = f_outside.result()
check(r.returncode == 1 and open(good, "rb").read() == kept,
      "outside the canary the recipe's exit still protects the checked-in recording")
for code, fut in ((0, f_fail0), (1, f_fail1)):
    r = fut.result()
    check(r.returncode == 1 and "expected an interrupted text turn" in r.stderr and "renderer and translator ok" not in r.stdout,
          f"error_during_execution without an aborted stream must fail the canary even on exit {code}: {r.stdout} {r.stderr[-500:]}")
r = f_changed.result()
check(r.returncode == 1 and "seen: system/brand_new_notice" in r.stderr and "renderer and translator ok" in r.stdout
      and "field stop_reason gone" in r.stdout, f"a new envelope fails the canary, a gone field is named: {r.stdout} {r.stderr[-500:]}")
check(open(os.path.join(CORPUS, "turn-interrupt-text.jsonl"), "rb").read() == kept
      and not [n for n in os.listdir(rec_tmp) if n.startswith("wire-canary-")], "the canary leaves the corpus as it was and no scratch")
# A scenario's absolute path, with or without .json, still records into scratch, never beside the scenario.
for given, fut in ((sc, f_given_json), (sc.removesuffix(".json"), f_given_stem)):
    r = fut.result()
    check(r.returncode == 0 and not [n for n in os.listdir(sc_path_dir) if n.endswith(".jsonl") and not n.endswith(".trace.jsonl")],
          f"{given}: the capture lands in scratch: {r.returncode} {os.listdir(sc_path_dir)} {r.stderr[-300:]}")
# A SIGTERM mid-recording reaches record once, which stops its program before the canary removes its scratch and exits.
held = replay_scenario("turn-interrupt-text", want, canary, timeout=60,
                       steps=lambda steps: steps + [{"wait": {"type": "never"}}])
left_before = set(os.listdir(rec_tmp))
canary_run = subprocess.Popen([WIRE_CHECK, "--record", "--claude", REPLAY, "--sandbox", rec_config, held],
                              env=os.environ | rec_env | _we | {"HOME": os.environ["HOME"]},
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
for _ in range(1000):
    if any(os.path.exists(os.path.join(rec_tmp, n, "capture.jsonl")) for n in set(os.listdir(rec_tmp)) - left_before):
        break
    select.select([], [], [], 0.02)
select.select([], [], [], 0.15)
canary_run.send_signal(signal.SIGTERM)
try:
    _, err = canary_run.communicate(timeout=30)
except subprocess.TimeoutExpired:
    canary_run.kill()
    _, err = canary_run.communicate()
replaying = subprocess.run(["pgrep", "-f", os.path.join(canary, "turn-interrupt-text.trace.jsonl")], capture_output=True).returncode
left = set(os.listdir(rec_tmp)) - left_before
check(canary_run.returncode == 128 + 15 and not left and replaying == 1 and "Traceback" not in err,
      f"a SIGTERM stops the canary and all it ran, leaving no scratch: {canary_run.returncode} {left} {replaying} {err[-400:]}")

if failures:
    raise SystemExit(f"fidelity_test: {len(failures)} failed")
print("fidelity_test: sdk-wire, claude-version, record-rpc, wire-check-captures, sanitize, claude-tap, record, pipeline, canary: all passed")
PY
