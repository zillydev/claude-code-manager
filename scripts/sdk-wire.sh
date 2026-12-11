#!/usr/bin/env bash
# The message types `claude` may print and the control requests either side may send, from the Agent SDK's sdk.d.ts
# at the installed `claude`'s version, into client/crates/ccm-core/tests/fixtures/claude-wire/sdk-wire.txt; and the
# upgrade gate over the recordings beside it, as corpus.txt classes them (--check, --structure).
USAGE="usage: scripts/sdk-wire.sh [--claude VERSION] [--from PACKAGE_DIR] [--out PATH] | --check | --structure
  (default)          npm pack the SDK matching \`claude --version\` (2.1.N is SDK 0.3.N; SDK_VERSION overrides)
  --claude VERSION   the SDK matching that claude instead; with --check, check against that claude
  --from DIR         an unpacked package (package.json, sdk.d.ts) instead of npm
  --out PATH         write there instead of claude-wire/sdk-wire.txt
  --check            the upgrade gate: --structure, then fail unless sdk-wire.txt and every current recording are for
                     \`claude --version\`; historical recordings are listed with the claude they were made on
  --structure        offline, on any claude: fail unless corpus.txt classifies every recording as current (re-recorded
                     on every upgrade, so it needs its recipe, scenarios/<name>.json) or historical (kept as recorded on
                     an older claude for compatibility, so it needs a meta line naming that claude), and every current
                     one exists with its recipe
  --corpus DIR       check the recordings in DIR instead of claude-wire/
Fails when a member of a listed union is not a string literal, or when the package is for another claude."
set -euo pipefail

CHECKOUT="$(cd "$(dirname "$0")/.." && pwd -P)"
CORPUS="$CHECKOUT/client/crates/ccm-core/tests/fixtures/claude-wire"
OUT="$CORPUS/sdk-wire.txt"
CLAUDE_VER=""
FROM=""
CHECK=""
while [ $# -gt 0 ]; do
  case "$1" in
    --claude) CLAUDE_VER="$2"; shift 2 ;;
    --from) FROM="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --corpus) CORPUS="$2"; shift 2 ;;
    --check) CHECK=version; shift ;;
    --structure) CHECK=structure; shift ;;
    -h|--help) echo "$USAGE"; exit 0 ;;
    *) echo "$USAGE" >&2; exit 2 ;;
  esac
done

if [ -n "$CHECK" ]; then
  if [ "$CHECK" = version ] && [ -z "$CLAUDE_VER" ]; then
    CLAUDE_VER="$(claude --version | awk '{print $1}')" || true
  fi
  python3 -I - "$CHECK" "$CORPUS" "$CLAUDE_VER" <<'PY'
import glob, json, os, sys

mode, data, installed = sys.argv[1:]
classes, problems = {}, []
with open(os.path.join(data, "corpus.txt")) as f:
    for n, line in enumerate(f, 1):
        line = line.split("#", 1)[0].strip()
        if not line:
            continue
        kind, _, name = line.partition(" ")
        name = name.strip()
        if kind not in ("current", "historical") or not name or " " in name:
            problems.append(f"corpus.txt:{n}: not `current NAME` or `historical NAME`: {line}")
        elif name in classes:
            problems.append(f"corpus.txt:{n}: {name} is classified twice")
        else:
            classes[name] = kind
made = {}
for path in sorted(glob.glob(os.path.join(data, "*.jsonl"))):
    with open(path) as f:
        try:
            first = json.loads(f.readline() or "{}")
        except ValueError:
            first = {}
    made[os.path.basename(path).removesuffix(".jsonl")] = (first.get("meta") or {}).get("claude") if isinstance(first, dict) else None
for name in sorted(set(made) - set(classes)):
    problems.append(f"{name}.jsonl is in no class: add `current {name}` (re-recorded on every upgrade, from its "
                    f"recipe) or `historical {name}` (kept as recorded) to corpus.txt")
def unreadable(path, lines):
    """Why path is not JSON (each line of it when `lines`), or None."""
    try:
        with open(path) as f:
            if lines:
                for n, line in enumerate(f, 1):
                    if line.strip() and not isinstance(json.loads(line), dict):
                        return f"line {n} is not a JSON object"
            else:
                json.load(f)
    except ValueError as e:
        return str(e)
    return None


for name, kind in sorted(classes.items()):
    recipe = os.path.join(data, "scenarios", name + ".json")
    if name not in made:
        problems.append(f"{kind} {name}: no {name}.jsonl" + (f" (scripts/record {name})" if kind == "current" else ""))
    elif kind == "current" and not os.path.isfile(recipe):
        problems.append(f"current {name}: no recipe (scenarios/{name}.json), so no upgrade can re-record it")
    elif kind == "current" and (why := unreadable(os.path.join(data, name + ".jsonl"), True)):
        problems.append(f"current {name}.jsonl: {why}")
    elif kind == "current" and (why := unreadable(recipe, False)):
        problems.append(f"current {name}: its recipe is not JSON: {why}")
    elif not made[name]:
        problems.append(f"{name}.jsonl: no meta line naming the claude it was recorded on")
for p in problems:
    print(f"claude-version: {p}")
if problems:
    sys.exit("claude-version: corpus.txt does not hold the corpus")
current = sorted(n for n, k in classes.items() if k == "current")
historical = sorted(n for n, k in classes.items() if k == "historical")
if mode == "structure":
    print(f"claude-version: {len(current)} current recordings, each with its recipe, and {len(historical)} historical")
    sys.exit(0)
if not installed:
    sys.exit("claude-version: no claude on PATH")
header = open(os.path.join(data, "sdk-wire.txt")).readline()
found = {"sdk-wire.txt": header.rsplit("claude ", 1)[-1].strip()} | {n + ".jsonl": made[n] for n in current}
off = {k: v for k, v in found.items() if v != installed}
for k, v in off.items():
    print(f"claude-version: {k}: claude {v}; installed: claude {installed}")
older = {}
for n in historical:
    older.setdefault(made[n], []).append(n)
for version, names in sorted(older.items()):
    print(f"claude-version: historical, as recorded on claude {version}: {len(names)} recordings")
todo = []
if "sdk-wire.txt" in off:
    todo.append("run scripts/sdk-wire.sh")
stale = [k[:-len(".jsonl")] for k in off if k.endswith(".jsonl")]
if stale:
    todo.append("re-record " + ", ".join(stale) + " (scripts/record <name>)")
if todo:
    todo.append("scripts/wire-check --record shows what the new claude changed")
    sys.exit("claude-version: " + "; ".join(todo))
print(f"claude-version: sdk-wire.txt and the {len(current)} current recordings are for claude {installed}")
PY
  exit
fi

if [ -z "$FROM" ]; then
  if [ -z "$CLAUDE_VER" ]; then
    CLAUDE_VER="$(claude --version | awk '{print $1}')"
  fi
  IFS=. read -r major minor patch <<<"$CLAUDE_VER"
  SDK_VERSION="${SDK_VERSION:-0.$((minor + 2)).$patch}"
  [ "$major" = 2 ] || { echo "sdk-wire: claude $CLAUDE_VER: set SDK_VERSION to the matching SDK" >&2; exit 2; }
  WORK="$(mktemp -d)"
  trap 'rm -rf "$WORK"' EXIT
  (cd "$WORK" && npm pack --silent "@anthropic-ai/claude-agent-sdk@$SDK_VERSION" >/dev/null)
  mkdir "$WORK/unpacked"
  tar xzf "$WORK"/*.tgz -C "$WORK/unpacked"
  FROM="$WORK/unpacked/package"
fi

python3 -I - "$FROM" "$OUT" "$CLAUDE_VER" <<'PY'
import json, os, re, sys

pkg, out, want_claude = sys.argv[1:]
meta = json.load(open(os.path.join(pkg, "package.json")))
sdk_ver, claude_ver = meta["version"], meta.get("claudeCodeVersion")
if want_claude and claude_ver != want_claude:
    sys.exit(f"sdk-wire: SDK {sdk_ver} is for claude {claude_ver}, not {want_claude}; set SDK_VERSION")
src = open(os.path.join(pkg, "sdk.d.ts")).read()

# Which side sends each control request is said only in each request's prose, so a new subtype fails until its prose
# is read and it is added to one set; mcp_message flows both ways.
CLI_SENDS = {"can_use_tool", "elicitation", "hook_callback", "mcp_message", "request_user_dialog"}
HOST_SENDS = {"apply_flag_settings", "background_tasks", "cancel_async_message", "file_suggestions",
    "get_binary_version", "get_context_usage", "get_hooks_listing", "get_session_cost", "get_settings",
    "get_task_output", "get_usage", "initialize", "interrupt", "list_models", "list_permission_rules", "mcp_call",
    "mcp_message", "mcp_read_resource", "mcp_reconnect", "mcp_set_servers", "mcp_status", "mcp_toggle", "read_file",
    "register_repo_root", "reload_output_styles", "reload_plugins", "reload_skills", "rename_session", "rewind_files",
    "seed_read_state", "set_color", "set_has_subscribers", "set_max_thinking_tokens", "set_model",
    "set_permission_mode", "stop_task", "update_settings"}


def strip_comments(s):
    out, i, n = [], 0, len(s)
    while i < n:
        c = s[i]
        if s.startswith("/*", i):
            i = s.index("*/", i + 2) + 2
        elif s.startswith("//", i):
            i = s.find("\n", i)
            i = n if i < 0 else i
        elif c in "'\"`":
            j = i + 1
            while s[j] != c:
                j += 2 if s[j] == "\\" else 1
            out.append(s[i:j + 1])
            i = j + 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


src = strip_comments(src)


def split_top(body, sep):
    """body split on sep where no bracket or string is open."""
    parts, depth, cur, i, quote = [], 0, [], 0, None
    while i < len(body):
        c = body[i]
        if quote:
            cur.append(c)
            if c == "\\":
                cur.append(body[i + 1])
                i += 1
            elif c == quote:
                quote = None
        elif c in "'\"`":
            quote = c
            cur.append(c)
        elif c in "{([<":
            depth += 1
            cur.append(c)
        elif c in "})]>" and not (c == ">" and i and body[i - 1] == "="):
            depth -= 1
            cur.append(c)
        elif c == sep and depth == 0:
            parts.append("".join(cur).strip())
            cur = []
        else:
            cur.append(c)
        i += 1
    parts.append("".join(cur).strip())
    return [p for p in parts if p]


def decl(name):
    m = re.search(r"(?:export )?declare type " + re.escape(name) + r"(?:<[^=]*>)? = ", src)
    if not m:
        sys.exit(f"sdk-wire: no declaration of {name}")
    body, depth, quote = [], 0, None
    for c in src[m.end():]:
        if quote:
            quote = None if c == quote else quote
        elif c in "'\"`":
            quote = c
        elif c in "{([":
            depth += 1
        elif c in "})]":
            depth -= 1
        elif c == ";" and depth == 0:
            break
        body.append(c)
    return "".join(body).strip()


def fields(obj):
    """An object literal's top-level fields, name to type text."""
    inner = obj.strip()[1:-1]
    got = {}
    for part in split_top(inner, ";"):
        m = re.match(r"(?:readonly\s+)?(\w+)\??\s*:\s*(.*)$", part, re.S)
        if m:
            got[m.group(1)] = m.group(2).strip()
    return got


def literals(text, where):
    vals = split_top(text, "|")
    bad = [v for v in vals if not re.fullmatch(r"'[^']*'", v)]
    if bad:
        sys.exit(f"sdk-wire: {where} is not a string literal: {' | '.join(bad)}")
    return [v[1:-1] for v in vals]


def members(name, seen=()):
    """The object types a union or alias stands for, each as its fields, following names and intersections."""
    if name in seen:
        return []
    body = decl(name)
    out = []
    for alt in split_top(body, "|"):
        merged = {}
        for part in split_top(alt, "&"):
            part = part.strip()
            if part.startswith("("):
                part = part[1:-1]
            if part.startswith("{"):
                merged.update(fields(part))
            elif re.fullmatch(r"(?:\w+\.)?\w+", part):
                sub = members(part.split(".")[-1], seen + (name,))
                if len(sub) != 1 and len(split_top(alt, "&")) > 1:
                    sys.exit(f"sdk-wire: {name}: intersection with the union {part}")
                if len(split_top(alt, "&")) == 1:
                    out.extend(sub)
                    merged = None
                    break
                merged.update(sub[0])
            else:
                sys.exit(f"sdk-wire: {name}: member {part[:60]!r} is not a type name or object literal")
        if merged is not None:
            out.append(merged)
    return out


types = set()
for m in members("StdoutMessage"):
    if "type" not in m:
        sys.exit(f"sdk-wire: a StdoutMessage member has no type field: {sorted(m)}")
    for t in literals(m["type"], "a StdoutMessage member's type"):
        if t in ("system", "result"):
            if "subtype" not in m:
                sys.exit(f"sdk-wire: a {t} member has no subtype")
            types.update(f"{t}/{s}" for s in literals(m["subtype"], f"a {t} member's subtype"))
        elif t != "control_request":  # listed by subtype below
            types.add(t)

requests = set()
unsorted = []
for m in members("SDKControlRequestInner"):
    for s in literals(m.get("subtype", "x"), "a control request's subtype"):
        requests |= {(s, who) for who, sends in (("cli", CLI_SENDS), ("host", HOST_SENDS)) if s in sends}
        if s not in CLI_SENDS | HOST_SENDS:
            unsorted.append(s)
if unsorted:
    sys.exit(f"sdk-wire: no sender known for {', '.join(unsorted)}: read its prose in sdk.d.ts and add it to "
             "CLI_SENDS or HOST_SENDS")

lines = [f"# @anthropic-ai/claude-agent-sdk {sdk_ver}, claude {claude_ver}"]
lines += sorted(types)
lines += [f"control_request/{s} {who}" for s, who in sorted(requests)]

with open(out, "w") as f:
    f.write("\n".join(lines) + "\n")

system = sum(t.startswith("system/") for t in types)
result = sum(t.startswith("result/") for t in types)
cli = sum(w == "cli" for _, w in requests)
print(f"sdk-wire: SDK {sdk_ver}, claude {claude_ver}: {len(types)} stdout types ({system} system, {result} result), "
      f"{len({s for s, _ in requests})} control requests ({cli} sent by cli, {len(requests) - cli} by host) -> {out}")
PY
