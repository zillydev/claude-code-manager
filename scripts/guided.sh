#!/usr/bin/env bash
# The guided-mode sandbox: a fixed Claude Code config dir, Agy root and app config dir that a visible dev
# window runs on. paths|env|login-check [--login]|reset|copy <id> [--cwd DIR]|settings <json>|release|status
set -euo pipefail

CHECKOUT="$(cd "$(dirname "$0")/.." && pwd)"
# Fixed path: the sandbox login lives in the keychain under it, so every worktree shares one login.
SANDBOX="${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager/guided"
SB_CLAUDE="$SANDBOX/claude"
SB_APP="$SANDBOX/app"
SB_AGY="$SANDBOX/agy"
SB_CACHE="$SANDBOX/cache"
OWNER="$SANDBOX/owner"
# Names the window's WebKit data store (CM_DATA_STORE), which each reset replaces.
STORE="$SANDBOX/store"
# Never CLAUDE_CONFIG_DIR or CCM_AGY_ROOT: inside a guided run they already point at the sandbox.
REAL_ROOT="${CLAUDE_REAL_ROOT:-$HOME/.claude}"
REAL_AGY_ROOT="${CCM_AGY_REAL_ROOT:-$HOME/.gemini/antigravity-cli}"
MIRRORED=(settings.json CLAUDE.md plugins skills hooks agents commands)

log() { printf '\033[1;36m[guided]\033[0m %s\n' "$*" >&2; }

# shellcheck source=scripts/sandbox-lib.sh
source "$CHECKOUT/scripts/sandbox-lib.sh"

login_check() {
  mkdir -p "$SB_CLAUDE"
  logged_in "$SB_CLAUDE" && return 0
  [[ "${1:-}" == --login ]] || return 1
  echo "Guided mode needs its own Claude login (one time only)."
  sandbox_claude "$SB_CLAUDE" auth login || true
  logged_in "$SB_CLAUDE" || { log "not logged in"; return 1; }
}

# Owner is the checkout that last reset the sandbox, and only it writes there; one whose folder is gone can be taken over.
claim() {
  local owner=""
  [[ -f "$OWNER" ]] && owner="$(cat "$OWNER")"
  if [[ -n "$owner" && "$owner" != "$CHECKOUT" ]]; then
    if [[ -d "$owner" ]]; then
      log "the sandbox is in use by $owner; it must finish (scripts/guided.sh release) first"
      exit 2
    fi
    log "taking over from $owner, which no longer exists"
  fi
}

# Plugin state and symlinks in the mirror name real-root paths; left alone, the sandbox `claude`
# would update and prune plugins in the real root.
repoint_mirror() {
  python3 -I - "$REAL_ROOT" "$SB_CLAUDE" "${MIRRORED[@]}" <<'PY'
import json, os, sys

real, sandbox, *mirrored = sys.argv[1:]
reals = {real.rstrip("/"), os.path.realpath(real)}

def to_sandbox(path):
    for r in reals:
        if path == r or path.startswith(r + "/"):
            return sandbox + path[len(r):]
    return None

def fix(value):
    if isinstance(value, str):
        return to_sandbox(value) or value
    if isinstance(value, list):
        return [fix(v) for v in value]
    if isinstance(value, dict):
        return {k: fix(v) for k, v in value.items()}
    return value

for name in ("installed_plugins.json", "known_marketplaces.json"):
    path = os.path.join(sandbox, "plugins", name)
    if os.path.isfile(path):
        with open(path, encoding="utf-8") as f:
            data = json.load(f)
        with open(path, "w", encoding="utf-8") as f:
            json.dump(fix(data), f, indent=2, ensure_ascii=False)
            f.write("\n")

# A link into a mirrored entry follows its clone; one elsewhere in the real root is dropped.
for name in mirrored:
    for dirpath, dirnames, filenames in os.walk(os.path.join(sandbox, name)):
        for entry in dirnames + filenames:
            link = os.path.join(dirpath, entry)
            if not os.path.islink(link):
                continue
            target = os.path.join(dirpath, os.readlink(link))
            inside = to_sandbox(os.path.normpath(target)) or to_sandbox(os.path.realpath(target))
            if inside is None:
                continue
            os.unlink(link)
            if os.path.relpath(inside, sandbox).split(os.sep)[0] in mirrored:
                os.symlink(inside, link)
            else:
                print(f"dropped {link}: it points at {target} in the real root", file=sys.stderr)
PY
}

# Mirrored setup is cloned with the real root's modes, which may be read-only.
wipe() { chmod -R u+w "$@" 2>/dev/null || true; rm -rf "$@"; }

reset() {
  mkdir -p "$SANDBOX"
  # Held from the owner check to the owner write, so two resets cannot both take the sandbox.
  lock "$OWNER.lock"
  claim
  mkdir -p "$SB_CLAUDE" "$SB_APP" "$SB_AGY"
  local f name src dst
  for f in "$SB_CLAUDE"/* "$SB_CLAUDE"/.[!.]* "$SB_CLAUDE"/..?*; do
    [[ -e "$f" || -L "$f" ]] || continue
    name="${f##*/}"
    [[ "$name" == .claude.json || "$name" == .credentials.json ]] || wipe "$f"
  done
  for f in "$SB_APP"/* "$SB_APP"/.[!.]* "$SB_APP"/..?* "$SB_AGY"/* "$SB_AGY"/.[!.]* "$SB_AGY"/..?*; do
    if [[ -e "$f" || -L "$f" ]]; then wipe "$f"; fi
  done
  wipe "$SANDBOX/scratch" "$SB_CACHE"
  web_store "$STORE" --new >/dev/null
  for name in "${MIRRORED[@]}"; do
    src="$REAL_ROOT/$name" dst="$SB_CLAUDE/$name"
    [[ -e "$src" ]] || continue
    # -H: a symlinked settings.json must land as a file, or the sandbox would write through it.
    cp -c -R -H "$src" "$dst" 2>/dev/null || { wipe "$dst"; cp -R -H "$src" "$dst"; }
    chmod -R u+w "$dst"
  done
  if ! repoint_mirror; then
    # A half-repointed mirror would still name real-root paths; drop it rather than leave that.
    for name in "${MIRRORED[@]}"; do wipe "$SB_CLAUDE/$name"; done
    log "could not repoint the mirrored setup at the sandbox; removed it, reset failed"
    exit 1
  fi
  printf '%s\n' "$CHECKOUT" >"$OWNER"
  unlock "$OWNER.lock"
  log "reset; owned by $CHECKOUT"
}

# An Agy session is a db under conversations/ and a folder under brain/, and names its workspace inside the db.
copy_agy() {
  python3 -I -B - "$CHECKOUT/scripts" "$REAL_AGY_ROOT" "$SB_AGY" "$SANDBOX/scratch" "$1" "$2" <<'PY'
import json, os, re, shutil, sqlite3, stat, sys, urllib.parse

sys.path.insert(0, sys.argv[1])
import agy_pb

real, sandbox, scratch, sid, cwd = sys.argv[2:]
src = os.path.join(real, "conversations", sid + ".db")
dest = os.path.join(sandbox, "conversations", sid + ".db")

def snapshot(path):
    """A read-only connection that sees every committed step."""
    # A -wal means agy may hold the db open: mode=ro reads through it. Without one, mode=ro would create
    # -wal and -shm in the real root, or fail where it cannot; immutable reads the file alone.
    modes = (["mode=ro"] if os.path.exists(path + "-wal") else []) + ["mode=ro&immutable=1"]
    for mode in modes:
        con = None
        try:
            con = sqlite3.connect(f"file:{urllib.parse.quote(path)}?{mode}", uri=True)
            con.execute("SELECT count(*) FROM steps").fetchone()
            return con, con.execute("SELECT data FROM trajectory_metadata_blob WHERE id = 'main'").fetchone()
        except sqlite3.Error as e:
            error = e
            if con is not None:
                con.close()
    sys.exit(f"could not read {path}: {error}")

source, row = snapshot(src)
blob = row[0] if row and row[0] else None

def recorded_workspace():
    """The metadata blob's workspace, else the newest executor's: agy 1.5.18 empties a resumed session's blob."""
    if blob and (uri := agy_pb.workspace_uri(blob)):
        return uri
    for (data,) in source.execute("SELECT data FROM executor_metadata ORDER BY idx DESC"):
        if data and (uri := agy_pb.executor_workspace_uri(data)):
            return uri
    return None

if not cwd:
    uri = recorded_workspace()
    if not uri:
        sys.exit(f"session {sid} records no workspace; pass --cwd")
    cwd = os.path.join(scratch, agy_pb.uri_path(uri).rstrip("/").rsplit("/", 1)[-1] or "root")
os.makedirs(cwd, exist_ok=True)
cwd = os.path.abspath(cwd)

for suffix in ("", "-wal", "-shm"):
    if os.path.exists(dest + suffix):
        os.remove(dest + suffix)
os.makedirs(os.path.dirname(dest), exist_ok=True)
copied = sqlite3.connect(dest)
source.backup(copied)
source.close()
if blob:
    copied.execute("UPDATE trajectory_metadata_blob SET data = ? WHERE id = 'main'", (agy_pb.rewrite_workspace(blob, cwd),))
for idx, data in copied.execute("SELECT idx, data FROM executor_metadata").fetchall():
    if data:
        copied.execute("UPDATE executor_metadata SET data = ? WHERE idx = ?", (agy_pb.rewrite_executor_workspace(data, cwd), idx))
copied.commit()
copied.close()

def clone(a, b):
    """Copy a file or tree; the real root's modes may be read-only."""
    if os.path.isdir(b):
        shutil.rmtree(b)
    os.makedirs(os.path.dirname(b), exist_ok=True)
    if os.path.isdir(a):
        shutil.copytree(a, b, symlinks=True)
    else:
        shutil.copyfile(a, b)
    for dirpath, _, filenames in os.walk(b):
        for path in [dirpath] + [os.path.join(dirpath, name) for name in filenames]:
            if not os.path.islink(path):
                os.chmod(path, os.stat(path).st_mode | stat.S_IWUSR)
    if os.path.isfile(b):
        os.chmod(b, os.stat(b).st_mode | stat.S_IWUSR)

def brain(root, conversation, *parts):
    return os.path.join(root, "brain", conversation, *parts)

if os.path.isdir(brain(real, sid)):
    clone(brain(real, sid), brain(sandbox, sid))
    # Step lines name pasted images and saved outputs by their path under the real brain folder,
    # plain or as a file:// uri, and agy may have spelled that folder through a symlink.
    new = brain(sandbox, sid)
    olds = dict.fromkeys([brain(real, sid), brain(os.path.realpath(real), sid)])
    swaps = [(make(old).encode(), make(new).encode()) for old in olds for make in (agy_pb.file_uri, str)]
    logs = brain(sandbox, sid, ".system_generated", "logs")
    for name in sorted(os.listdir(logs)) if os.path.isdir(logs) else []:
        if re.fullmatch(r"transcript.*\.jsonl", name):
            path = os.path.join(logs, name)
            with open(path, "rb") as f:
                text = f.read()
            for a, b in swaps:
                text = text.replace(a, b)
            with open(path, "wb") as f:
                f.write(text)
    # A subagent is a conversation of its own; the session's Agent calls read its effort from its transcript.
    manifests = brain(sandbox, sid, ".system_generated", "subagents")
    for name in sorted(os.listdir(manifests)) if os.path.isdir(manifests) else []:
        try:
            with open(os.path.join(manifests, name), encoding="utf-8") as f:
                sub = json.load(f).get("conversationId")
        except (ValueError, AttributeError, OSError):
            continue
        if isinstance(sub, str) and re.fullmatch(r"[0-9A-Za-z-]+", sub):
            log = (".system_generated", "logs", "transcript_full.jsonl")
            if os.path.isfile(brain(real, sub, *log)) and not os.path.exists(brain(sandbox, sub, *log)):
                clone(brain(real, sub, *log), brain(sandbox, sub, *log))
title = os.path.join("annotations", sid + ".pbtxt")
if os.path.isfile(os.path.join(real, title)):
    clone(os.path.join(real, title), os.path.join(sandbox, title))
os.makedirs(os.path.join(sandbox, "presence"), exist_ok=True)
open(os.path.join(sandbox, "presence", sid + ".lock"), "wb").close()
print(dest)
PY
}

copy() {
  local id="${1:-}" dir="" src
  [[ -n "$id" ]] || { echo "usage: $0 copy <session-id> [--cwd DIR]" >&2; exit 3; }
  # Ids feed a glob and a path: no wildcards or `..`.
  [[ "$id" =~ ^[0-9A-Za-z-]+$ ]] || { log "invalid session id: $id"; exit 3; }
  shift
  claim
  if [[ "${1:-}" == --cwd ]]; then dir="${2:?--cwd needs a folder}"; fi
  local found=("$REAL_ROOT"/projects/*/"$id".jsonl)
  src="${found[0]}"
  if [[ ! -f "$src" ]]; then
    if [[ -f "$REAL_AGY_ROOT/conversations/$id.db" ]]; then
      copy_agy "$id" "$dir"
      return
    fi
    log "no session $id under $REAL_ROOT/projects or $REAL_AGY_ROOT/conversations"
    exit 1
  fi
  if [[ -z "$dir" ]]; then
    dir="$(python3 -I -c '
import json, sys
for line in open(sys.argv[1], encoding="utf-8"):
    try:
        cwd = json.loads(line).get("cwd")
    except (ValueError, AttributeError):
        continue
    if isinstance(cwd, str) and cwd:
        print(cwd.rstrip("/").rsplit("/", 1)[-1] or "root")
        break
' "$src")"
    [[ -n "$dir" ]] || { log "session $id records no cwd; pass --cwd"; exit 1; }
    dir="$SANDBOX/scratch/$dir"
  fi
  mkdir -p "$dir"
  dir="$(cd "$dir" && pwd)"
  python3 -I - "$src" "$dir" "$SB_CLAUDE/projects" "$id" <<'PY'
import json, os, re, shutil, sys

src, cwd, projects, sid = sys.argv[1:]
dest = os.path.join(projects, re.sub(r"[^A-Za-z0-9]", "-", cwd))

def rewrite(src_path, dest_path):
    os.makedirs(os.path.dirname(dest_path), exist_ok=True)
    with open(src_path, encoding="utf-8") as fin, open(dest_path, "w", encoding="utf-8") as fout:
        for line in fin:
            try:
                obj = json.loads(line)
            except ValueError:
                fout.write(line)
                continue
            if isinstance(obj, dict) and "cwd" in obj:
                obj["cwd"] = cwd
                line = json.dumps(obj, ensure_ascii=False, separators=(",", ":")) + "\n"
            fout.write(line)

rewrite(src, os.path.join(dest, sid + ".jsonl"))
subagents = os.path.join(os.path.dirname(src), sid, "subagents")
if os.path.isdir(subagents):
    for name in sorted(os.listdir(subagents)):
        to = os.path.join(dest, sid, "subagents", name)
        if name.endswith(".jsonl"):
            rewrite(os.path.join(subagents, name), to)
        elif name.endswith(".meta.json"):
            shutil.copyfile(os.path.join(subagents, name), to)
print(os.path.join(dest, sid + ".jsonl"))
PY
}

settings() {
  [[ -n "${1:-}" ]] || { echo "usage: $0 settings '<json object>'" >&2; exit 3; }
  claim
  mkdir -p "$SB_APP"
  python3 -I - "$SB_APP/config.json" "$1" <<'PY'
import json, os, sys

path, patch = sys.argv[1], json.loads(sys.argv[2])
if not isinstance(patch, dict):
    sys.exit("settings: expected a JSON object")
config = {}
if os.path.exists(path):
    with open(path, encoding="utf-8") as f:
        config = json.load(f)
config.update(patch)
with open(path + ".tmp", "w", encoding="utf-8") as f:
    json.dump(config, f, indent=2)
    f.write("\n")
os.replace(path + ".tmp", path)
PY
}

release() {
  if [[ -f "$OWNER" && "$(cat "$OWNER")" == "$CHECKOUT" ]]; then
    rm -f "$OWNER"
    log "released"
  elif [[ -f "$OWNER" ]]; then
    log "not released: owned by $(cat "$OWNER")"
  fi
}

status() {
  echo "root=$SANDBOX"
  echo "claude=$SB_CLAUDE"
  echo "app=$SB_APP"
  echo "agy=$SB_AGY"
  if [[ -f "$OWNER" ]]; then echo "owner=$(cat "$OWNER")"; else echo "owner=free"; fi
  if ! command -v claude >/dev/null; then echo "login=unknown (no claude on PATH)"
  elif logged_in "$SB_CLAUDE"; then echo "login=yes"
  else echo "login=no"; fi
}

case "${1:-}" in
  paths) printf 'root=%s\nclaude=%s\napp=%s\nagy=%s\ncache=%s\n' "$SANDBOX" "$SB_CLAUDE" "$SB_APP" "$SB_AGY" "$SB_CACHE" ;;
  env)
    mkdir -p "$SB_CLAUDE" "$SB_APP" "$SB_AGY"
    printf 'export CLAUDE_CONFIG_DIR=%q\nexport CLAUDE_CODE_MANAGER_CONFIG_DIR=%q\nexport CCM_AGY_ROOT=%q\nexport CLAUDE_CODE_MANAGER_CACHE_DIR=%q\nexport CM_DATA_STORE=%q\nexport CM_GUIDED=1\n' \
      "$SB_CLAUDE" "$SB_APP" "$SB_AGY" "$SB_CACHE" "$(web_store "$STORE")"
    ;;
  login-check) login_check "${2:-}" ;;
  reset) reset ;;
  copy) shift; copy "$@" ;;
  settings) settings "${2:-}" ;;
  release) release ;;
  status) status ;;
  *) echo "usage: $0 paths|env|login-check [--login]|reset|copy <id> [--cwd DIR]|settings <json>|release|status" >&2; exit 3 ;;
esac
