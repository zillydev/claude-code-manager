#!/usr/bin/env bash
# A hidden copy of the app for a coding agent to drive with scripts/ui (src/agent_bridge.rs),
# with its own Vite server, WebKit data store and throwaway config dir. One per checkout:
# start|stop|restart [--keep-state] [--config JSON] [--sandbox DIR] [--agy-sandbox DIR] [--agy-home DIR] [--real-claude [--tap]] [--real-agy]|status|logs|paths|list|donor
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_DIR="$ROOT/crates/app"
FRONTEND_DIR="$APP_DIR/frontend"
APP_BIN="${CARGO_TARGET_DIR:-$ROOT/target}/debug/claude-code-manager-app"
# Short and per checkout: the socket path must stay under macOS's 104-byte limit.
STATE="/tmp/ccm-agent-$(printf %s "$ROOT" | shasum | cut -c1-8)"
CONFIG_DIR="$STATE/config"
# Discovery's cache file: the copy never reads or writes the user's own (app::cache_dir).
CACHE_DIR="$STATE/cache"
SOCK="$CONFIG_DIR/agent.sock"
# Byte-identical to scripts/dev.sh's default, so this build and `make dev` share one binary.
export TAURI_CONFIG='{"build":{"devUrl":"http://localhost:5173"}}'

KEEP_STATE=""
# config.json the copy starts on; serde fills what it leaves out (e.g. {"sessions":{"chatPaneEnabled":true}}).
CONFIG_JSON=""
SANDBOX=""
AGY_SANDBOX=""
AGY_HOME=""
REAL_CLAUDE=""
TAP=""
REAL_AGY=""
LANE="$ROOT/scripts/real-claude.sh"
AGY_LANE="$ROOT/scripts/real-agy.sh"

log() { printf '\033[1;35m[agent-app]\033[0m %s\n' "$*" >&2; }

# shellcheck source=scripts/sandbox-lib.sh
source "$ROOT/scripts/sandbox-lib.sh"

alive() { [[ -f "$STATE/$1.pid" ]] && kill -0 "$(cat "$STATE/$1.pid")" 2>/dev/null; }

# Whether process $1 ends within 10 s.
ends() {
  for _ in $(seq 40); do
    kill -0 "$1" 2>/dev/null || return 0
    sleep 0.25
  done
  return 1
}

# Through the app's own quit (RunEvent::Exit), so what quitting writes gets written; a signal only for an app that
# does not answer or end.
quit_app() {
  local pid
  pid="$(cat "$STATE/app.pid")"
  if [[ -S "$SOCK" ]] && python3 -I -c 'import socket, sys
s = socket.socket(socket.AF_UNIX)
s.settimeout(3)
s.connect(sys.argv[1])
s.sendall(b"{\"cmd\":\"quit\"}\n")
s.recv(4096)' "$SOCK" 2>/dev/null && ends "$pid"; then
    return 0
  fi
  log "the app did not quit; sending it a signal"
  kill "$pid" 2>/dev/null || true
  ends "$pid" || kill -9 "$pid" 2>/dev/null || true
}

stop() {
  if alive app; then
    quit_app
    log "stopped app"
  fi
  # Ended, not just signalled: the next start serves the page from the same port.
  if alive vite; then
    kill "$(cat "$STATE/vite.pid")" 2>/dev/null || true
    ends "$(cat "$STATE/vite.pid")" || kill -9 "$(cat "$STATE/vite.pid")" 2>/dev/null || true
    log "stopped vite"
  fi
  rm -f "$STATE/app.pid" "$STATE/vite.pid" "$SOCK" "$STATE/agy-home"
  # The contract's cleanup hook: whatever the copy's stand-ins left in its Claude sandbox.
  if [[ -f "$STATE/claude-sandbox" ]]; then
    if [[ -x "$ROOT/scripts/sandbox-cleanup" ]]; then "$ROOT/scripts/sandbox-cleanup" "$(cat "$STATE/claude-sandbox")" || true; fi
    rm -f "$STATE/claude-sandbox"
  fi
}

# Only a claim whose claimer has ended: a recording running in this worktree keeps its own.
release_lane() { "$LANE" release --idle 2>/dev/null || true; }
release_agy_lane() { "$AGY_LANE" release --idle 2>/dev/null || true; }

# A start that fails before a copy runs gives back what it claimed; a lane copy still running keeps it.
give_back_claims() {
  [[ -z "${LANE_UP:-}" ]] || return 0
  alive app && return 0
  if [[ -n "${LANE_CLAIMED:-}" ]]; then "$LANE" release 2>/dev/null || true; fi
  if [[ -n "${AGY_LANE_CLAIMED:-}" ]]; then "$AGY_LANE" release 2>/dev/null || true; fi
}

# The real `claude` on PATH, never the claude-tracked wrapper, which would tie the lane's sessions to the user's windows.
real_claude() {
  local c wrapper
  wrapper="$(realpath "$HOME/.local/bin/claude-tracked" 2>/dev/null || true)"
  while IFS= read -r c; do
    [[ "$(realpath "$c")" == "$wrapper" ]] || { printf '%s\n' "$c"; return 0; }
  done < <(type -ap claude)
  return 1
}

# The lane: the agents' sandbox, claimed and logged in, and the real `claude` (or the tap, given it as CM_TAP_BIN) as CM_CLAUDE_BIN.
claim_lane() {
  [[ -z "${LANE_CLAIMED:-}" ]] || return 0
  local bin real
  real="$(real_claude)" || { log "no claude on PATH for --real-claude"; exit 3; }
  bin="$real"
  if [[ -n "$TAP" ]]; then
    bin="$ROOT/scripts/claude-tap"
    [[ -x "$bin" ]] || { log "--tap needs scripts/claude-tap in this checkout"; exit 3; }
    # The tap runs the real claude it is given and writes under the copy's state dir.
    export CM_TAP_BIN="$real"
  fi
  "$LANE" claim --pid $$
  LANE_CLAIMED=1
  trap give_back_claims EXIT
  if ! "$LANE" status | grep -qx 'login=yes'; then
    log "the agents' sandbox ($("$LANE" path)) is not logged in; the user logs it in once"
    exit 2
  fi
  SANDBOX="$("$LANE" path)"
  export CM_CLAUDE_BIN="$bin"
}

# The agy lane: the agents' agy home, claimed and signed in, as the home the copy starts the installed agy under and
# the Agy root it lists.
claim_agy_lane() {
  [[ -z "${AGY_LANE_CLAIMED:-}" ]] || return 0
  command -v agy >/dev/null || { log "no agy on PATH for --real-agy"; exit 3; }
  "$AGY_LANE" claim --pid $$
  AGY_LANE_CLAIMED=1
  trap give_back_claims EXIT
  if ! "$AGY_LANE" status | grep -qx 'login=yes'; then
    log "the agents' agy home ($("$AGY_LANE" path)) is not signed in; the user signs it in once: $AGY_LANE login"
    exit 2
  fi
  AGY_HOME="$("$AGY_LANE" path)"
  AGY_SANDBOX="$("$AGY_LANE" root)"
  mkdir -p "$AGY_SANDBOX"
}

# Outside the lane the copy may start only this checkout's stand-in, and only on a sandbox (agent_bridge.rs).
check_claude_bin() {
  local bin="${CM_CLAUDE_BIN:-}" allowed="$ROOT/scripts/fake-claude"
  [[ -n "$bin" ]] || return 0
  if [[ -e "$bin" && -e "$allowed" && "$(realpath "$bin")" == "$(realpath "$allowed")" ]]; then
    export CM_CLAUDE_BIN="$allowed"
    return 0
  fi
  log "CM_CLAUDE_BIN=$bin is not this checkout's scripts/fake-claude; the real claude runs only with --real-claude (the tap with --real-claude --tap)"
  exit 3
}

# A directory flag as an absolute path: the copy's children resolve a relative one against their own cwd.
absolute() { mkdir -p "$1" && (cd "$1" && pwd -P); }

# The guided and agents' sandboxes hold the user's logins and sessions: only the lane, or the user's guided
# window, runs on one. $1 is the flag, $2 its directory.
check_sandbox() {
  local base="${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager" root
  for root in "$base/agents" "$base/guided"; do
    if python3 -I -c 'import os, sys; a, b = (os.path.realpath(p) for p in sys.argv[1:]); sys.exit(0 if a == b or a.startswith(b + os.sep) or b.startswith(a + os.sep) else 1)' "$2" "$root"; then
      log "$1 $2 overlaps $root, which only the real-claude lane (--real-claude) or the user's guided window runs on"
      exit 3
    fi
  done
}

# The checkout's own port, below the range the system hands out, so every start serves the page from one origin,
# whose localStorage a --keep-state start finds again. One taken by something else moves it to the next free one.
# $1, when given, is where the search starts instead.
checkout_port() {
  python3 -I -c 'import hashlib, socket, sys
first = int(sys.argv[2]) if sys.argv[2:] else 20000 + int(hashlib.sha1(sys.argv[1].encode()).hexdigest(), 16) % 20000
def free(port):
    # Vite listens on localhost, either family, and reuses an address in TIME_WAIT: so does this.
    for family, host in ((socket.AF_INET, "127.0.0.1"), (socket.AF_INET6, "::1")):
        s = socket.socket(family)
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            s.bind((host, port))
        except OSError:
            return False
        finally:
            s.close()
    return True
print(next(p for p in range(first, first + 100) if free(p)))' "$ROOT" "$@"
}

# Whether cargo is building in checkout $1: it holds an flock on target/debug/.cargo-lock for the whole build.
# A non-blocking try, released at once, tells without waiting.
building() {
  python3 -I -c 'import fcntl, sys
try:
    f = open(sys.argv[1], "rb")
except OSError:
    sys.exit(1)
try:
    fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    sys.exit(0)
sys.exit(1)' "$1/target/debug/.cargo-lock"
}

# The checkout of this repo (main or another worktree) that built the app most recently and is not building now:
# a target cloned mid-build is half written. A copy's own throwaway worktrees (under /tmp/ccm-agent-*) never count.
donor() {
  local w here
  # git names worktrees by their resolved path.
  here="$(cd "$ROOT" && pwd -P)"
  git -C "$ROOT" worktree list --porcelain | sed -n 's/^worktree //p' | while IFS= read -r w; do
    if [[ "$w" == /tmp/ccm-agent-* || "$w" == /private/tmp/ccm-agent-* ]]; then continue; fi
    if [[ "$w" != "$here" && -x "$w/target/debug/claude-code-manager-app" ]]; then
      printf '%s\t%s\n' "$(stat -f %m "$w/target/debug/claude-code-manager-app")" "$w"
    fi
  done | sort -rn | cut -f2 | while IFS= read -r w; do
    if building "$w"; then log "skipping $w: cargo is building there"; else printf '%s\n' "$w"; break; fi
  done
}

# The packages under build dir $1 whose build-script outputs name another checkout of the repo (tauri's permission
# lists; a donor's donor too): they would fail once that checkout is removed. Cargo rewrites its own output files.
foreign_outputs() {
  local checkouts=()
  mapfile -t checkouts < <(git -C "$ROOT" worktree list --porcelain | sed -n 's/^worktree //p')
  python3 -I - "$ROOT" "$1" "${checkouts[@]}" <<'PY'
import os, re, sys

root, build, *checkouts = sys.argv[1:]
own = [p.encode() + b"/" for p in {root, os.path.realpath(root)}]
others = [w.encode() + b"/" for w in checkouts if w not in {root, os.path.realpath(root)}]


def foreign(text):
    # The main checkout's path begins every worktree's: an occurrence is this checkout's own only when one of its
    # own spellings matches there and is the longer of the two.
    for other in others:
        at = text.find(other)
        while at >= 0:
            if not any(text.startswith(o, at) and len(o) > len(other) for o in own):
                return True
            at = text.find(other, at + 1)
    return False


pkgs = set()
for entry in os.listdir(build) if os.path.isdir(build) else []:
    m = re.fullmatch(r"(.+)-[0-9a-f]{16}", entry)
    if not m:
        continue
    for dirpath, _, files in os.walk(os.path.join(build, entry, "out")):
        for name in files:
            try:
                if foreign(open(os.path.join(dirpath, name), "rb").read()):
                    pkgs.add(m.group(1))
            except OSError:
                pass
print("\n".join(sorted(pkgs)))
PY
}

# Clones $1's target into target.tmp while holding its build lock (a build starting there waits for the copy), cleans
# the packages that name other checkouts, and only then puts it in place: a failure leaves no half-pinned target.
clone_target() {
  local from="$1" tmp="$ROOT/target.tmp" pkgs known
  rm -rf "$tmp"
  python3 -I -c 'import fcntl, subprocess, sys
try:
    lock = open(sys.argv[1], "rb")
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    sys.exit("cargo started building there")
except OSError:
    pass
sys.exit(subprocess.run(["cp", "-c", "-Rp", sys.argv[2], sys.argv[3]]).returncode)' \
    "$from/target/debug/.cargo-lock" "$from/target" "$tmp" || return 1
  pkgs="$(foreign_outputs "$tmp/debug/build")" || return 1
  if [[ -n "$pkgs" ]]; then
    # Only names this checkout's lockfile knows: cargo clean -p refuses any other.
    known="$(cd "$ROOT" && cargo metadata --format-version 1 --offline 2>/dev/null |
      python3 -I -c 'import json, sys; print("\n".join(sorted({p["name"] for p in json.load(sys.stdin)["packages"]})))')" || return 1
    pkgs="$(comm -12 <(sort -u <<<"$pkgs") <(sort -u <<<"$known"))"
  fi
  if [[ -n "$pkgs" ]]; then
    log "cleaning what names another checkout: $(tr '\n' ' ' <<<"$pkgs")"
    # shellcheck disable=SC2046
    (cd "$ROOT" && cargo clean --target-dir "$tmp" $(printf -- '-p %s ' $pkgs)) >>"$STATE/build.log" 2>&1 || return 1
  fi
  mv "$tmp" "$ROOT/target"
}

# A fresh worktree starts from the donor's caches: APFS clones are instant and copy-on-write,
# and cargo then rebuilds only the workspace crates instead of every dependency.
seed() {
  local from lock=crates/app/frontend/package-lock.json
  [[ -z "${CARGO_TARGET_DIR:-}" && ! -e "$ROOT/target" ]] || [[ ! -e "$FRONTEND_DIR/node_modules" ]] || return 0
  from="$(donor)"
  [[ -n "$from" ]] || return 0
  if [[ -z "${CARGO_TARGET_DIR:-}" && ! -e "$ROOT/target" ]]; then
    log "cloning $from/target"
    clone_target "$from" || { rm -rf "$ROOT/target.tmp"; log "could not prime from $from; building from scratch"; }
  fi
  if [[ ! -e "$FRONTEND_DIR/node_modules" && -d "$from/crates/app/frontend/node_modules" ]] &&
    cmp -s "$from/$lock" "$ROOT/$lock"; then
    log "cloning $from node_modules"
    cp -c -Rp "$from/crates/app/frontend/node_modules" "$FRONTEND_DIR/node_modules" 2>/dev/null ||
      rm -rf "$FRONTEND_DIR/node_modules"
  fi
}

build() {
  mkdir -p "$STATE"
  seed
  if [[ ! -x "$FRONTEND_DIR/node_modules/.bin/vite" ]]; then
    log "installing frontend dependencies"
    npm --prefix "$FRONTEND_DIR" install --no-audit --no-fund >"$STATE/npm.log" 2>&1
  fi
  log "building"
  if ! (cd "$ROOT" && cargo build -p claude-code-manager-app >"$STATE/build.log" 2>&1); then
    tail -40 "$STATE/build.log" >&2
    log "build failed (full log: $STATE/build.log)"
    if alive app; then log "the running copy keeps its previous build"; fi
    exit 1
  fi
}

start() {
  if alive app; then
    # --keep-state asks nothing of a running copy.
    if [[ -n "$SANDBOX$AGY_SANDBOX$AGY_HOME$REAL_CLAUDE$REAL_AGY$CONFIG_JSON" ]]; then
      log "already running: its sandbox and lane are set at start (scripts/agent-app.sh restart $FLAGS)"
      exit 3
    fi
    log "already running (scripts/agent-app.sh restart to rebuild)"
    return 0
  fi
  stop
  if [[ -n "$REAL_CLAUDE" ]]; then claim_lane; else release_lane; fi
  if [[ -n "$REAL_AGY" ]]; then claim_agy_lane; else release_agy_lane; fi
  mkdir -p "$STATE"
  printf '%s\n' "$ROOT" >"$STATE/worktree"
  if [[ -z "$KEEP_STATE" ]]; then rm -rf "$CONFIG_DIR" "$CACHE_DIR"; fi
  # A fresh start drops the last run's data store, so nothing an earlier run wrote is in it.
  local store
  if [[ -z "$KEEP_STATE" ]]; then store="$(web_store "$STATE/store" --new)"; else store="$(web_store "$STATE/store")"; fi
  mkdir -p "$CONFIG_DIR"
  if [[ -n "$CONFIG_JSON" ]]; then printf '%s\n' "$CONFIG_JSON" >"$CONFIG_DIR/config.json"; fi

  build

  local port
  if [[ -n "$KEEP_STATE" && -f "$STATE/port" ]]; then
    port="$(checkout_port "$(cat "$STATE/port")")"
    if [[ "$port" != "$(cat "$STATE/port")" ]]; then
      log "port $(cat "$STATE/port"), whose origin holds the kept localStorage, is taken: --keep-state cannot keep it"
      exit 1
    fi
  else
    port="$(checkout_port)"
  fi
  (cd "$FRONTEND_DIR" && CM_PORT="$port" exec nohup node_modules/.bin/vite >"$STATE/vite.log" 2>&1) &
  echo $! >"$STATE/vite.pid"
  for _ in $(seq 120); do
    curl -s -o /dev/null "http://localhost:$port" && break
    alive vite || { tail -20 "$STATE/vite.log" >&2; log "vite exited"; exit 1; }
    sleep 0.5
  done
  echo "$port" >"$STATE/port"

  if command -v yabai >/dev/null; then
    yabai -m rule --remove ccm-agent >/dev/null 2>&1 || true
    yabai -m rule --add label=ccm-agent title='^CCM Agent$' manage=off >/dev/null 2>&1 || true
  fi

  # The app's terminals start claude, which would otherwise inherit the launching Claude Code
  # session's markers: no transcript, that session's permission mode and messaging socket.
  # CCM_AGY_*: a root or home set for another run must not choose this copy's Agy sessions.
  # CM_TAP_* and CM_LANE_*: only the lane sets them, below.
  local scrub=() v
  for v in $(compgen -e); do
    if [[ "$v" == CLAUDE* || "$v" == CCM_AGY_* || "$v" == CM_LANE_* ]]; then scrub+=(-u "$v"); fi
    if [[ "$v" == CM_TAP_* && ( -z "$TAP" || "$v" != CM_TAP_BIN ) ]]; then scrub+=(-u "$v"); fi
  done
  # Set after the scrub, which would otherwise remove them. A sandbox for one provider puts the
  # other on an empty root: a sandboxed copy never shows real sessions.
  local sandbox_env=() claude_root="$SANDBOX" agy_root="$AGY_SANDBOX"
  if [[ -n "$SANDBOX$AGY_SANDBOX" ]]; then
    if [[ -z "$claude_root" ]]; then claude_root="$STATE/empty-claude"; rm -rf "$claude_root"; fi
    if [[ -z "$agy_root" ]]; then agy_root="$STATE/empty-agy"; rm -rf "$agy_root"; fi
    mkdir -p "$claude_root" "$agy_root"
    sandbox_env=(CLAUDE_CONFIG_DIR="$claude_root" CCM_AGY_ROOT="$agy_root")
    printf '%s\n' "$claude_root" >"$STATE/claude-sandbox"
  fi
  # The only home this copy may start agy under: without one it refuses, since agy writes to $HOME.
  if [[ -n "$AGY_HOME" ]]; then sandbox_env+=(CCM_AGY_HOME="$AGY_HOME"); fi
  if [[ -n "$REAL_AGY" ]]; then printf '%s\n' "$AGY_HOME" >"$STATE/agy-home"; fi
  # The lane's sessions run only under this state dir (agent_bridge::refuse_lane_cwd).
  if [[ -n "$REAL_CLAUDE" ]]; then sandbox_env+=(CM_LANE_ROOT="$STATE"); fi
  # The backend's zone matches the page's (agent_bridge pins it there: TZ never reaches the WebContent process).
  env "${scrub[@]}" "${sandbox_env[@]+"${sandbox_env[@]}"}" TZ=UTC CM_AGENT=1 CM_DEV_URL="http://localhost:$port" CM_DATA_STORE="$store" \
    CLAUDE_CODE_MANAGER_CONFIG_DIR="$CONFIG_DIR" CLAUDE_CODE_MANAGER_CACHE_DIR="$CACHE_DIR" \
    nohup "$APP_BIN" >"$STATE/app.log" 2>&1 &
  echo $! >"$STATE/app.pid"

  for _ in $(seq 60); do
    [[ -S "$SOCK" ]] && break
    alive app || { tail -20 "$STATE/app.log" >&2; log "app exited"; exit 1; }
    sleep 0.5
  done
  [[ -S "$SOCK" ]] || { log "no bridge socket after 30s (log: $STATE/app.log)"; exit 1; }
  "$ROOT/scripts/ui" wait '#root > *' --timeout 30 >/dev/null
  # Hidden pages freeze rAF and throttle timers; ready means the ghost window is ordered in.
  for _ in $(seq 40); do
    [[ "$("$ROOT/scripts/ui" js 'document.visibilityState')" == visible ]] && break
    sleep 0.25
  done
  LANE_UP=1
  log "ready: vite :$port, config $CONFIG_DIR"
}

# Every running copy on this machine, what it runs on and the memory its processes hold; then who holds the
# guided and the agents' sandboxes.
list_copies() {
  python3 -I - "$(sed -n 's/^root=//p' <("$ROOT/scripts/guided.sh" paths))" "$("$LANE" path)" <<'PY'
import glob, json, os, socket, subprocess, sys

guided, agents = sys.argv[1:]
table = {}
for line in subprocess.run(["ps", "-axo", "pid=,ppid=,rss=,etime=,command="], capture_output=True, text=True).stdout.splitlines():
    pid, ppid, rss, etime, command = line.split(None, 4)
    table[int(pid)] = (int(ppid), int(rss), etime, command)


def read(path):
    try:
        return open(path).read().strip()
    except OSError:
        return None


def alive(path):
    pid = read(path)
    return int(pid) if pid and pid.isdigit() and int(pid) in table else None


def web_process(state):
    # The web content process is launchd's child, not the app's: the copy's bridge asks WebKit for it.
    try:
        s = socket.socket(socket.AF_UNIX)
        s.settimeout(3)
        s.connect(os.path.join(state, "config", "agent.sock"))
        s.sendall(b'{"cmd":"native","window":"main"}\n')
        buf = b""
        while not buf.endswith(b"\n"):
            chunk = s.recv(65536)
            if not chunk:
                break
            buf += chunk
        return json.loads(buf).get("webProcess")
    except (OSError, ValueError):
        return None


def row(kind, pid):
    words = table[pid][3].split()
    what = " ".join([os.path.basename(words[0])] + words[1:3])[:60]
    print(f"  {kind:<6} {pid:>7} {table[pid][1] / 1024:>7.0f} MB  {what}")
    return table[pid][1]


copies = 0
for state in sorted(glob.glob("/tmp/ccm-agent-*")):
    app = alive(os.path.join(state, "app.pid"))
    # A pid left in a stopped copy's state dir may since name another process.
    if app is None or not table[app][3].split()[0].endswith("/target/debug/claude-code-manager-app"):
        continue
    copies += 1
    worktree = read(os.path.join(state, "worktree")) or table[app][3].split("/target/debug/")[0]
    sandbox = read(os.path.join(state, "claude-sandbox"))
    on = "the real ~/.claude" if not sandbox else ("the lane, " + sandbox if sandbox == agents else sandbox)
    print(f"{worktree}\n  state {state}, up {table[app][2]}, Claude sessions from {on}")
    total = row("app", app)
    web = web_process(state)
    if web in table:
        total += row("web", web)
    else:
        print("  web          ?           the bridge did not name it")
    vite = alive(os.path.join(state, "vite.pid"))
    if vite is not None:
        total += row("vite", vite)
    kids, stack = [], [app]
    while stack:
        parent = stack.pop()
        found = [pid for pid, entry in table.items() if entry[0] == parent]
        kids += found
        stack += found
    for pid in sorted(kids):
        total += row("child", pid)
    print(f"  total  {total / 1024:>15.0f} MB")
if not copies:
    print("no agent copy is running")
owner = read(os.path.join(guided, "owner"))
print(f"guided sandbox: {'held by ' + owner if owner else 'free'}")
PY
  printf "agents' sandbox: %s\n" "$("$LANE" holder)"
  printf "agents' agy home: %s\n" "$("$AGY_LANE" holder)"
}

cmd="${1:-}"
shift || true
FLAGS="$*"
if [[ "$cmd" == start || "$cmd" == restart ]]; then
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --keep-state) KEEP_STATE=1; shift ;;
      # The app reads a config it cannot parse as all defaults, so a typo would start the copy on the wrong settings.
      --config) python3 -I -c 'import json, sys; sys.exit(not isinstance(json.loads(sys.argv[1]), dict))' "${2:-}" 2>/dev/null || { echo "--config needs a JSON object" >&2; exit 3; }; CONFIG_JSON="$2"; shift 2 ;;
      --sandbox) [[ -n "${2:-}" ]] || { echo "--sandbox needs a directory" >&2; exit 3; }; SANDBOX="$2"; shift 2 ;;
      --agy-sandbox) [[ -n "${2:-}" ]] || { echo "--agy-sandbox needs a directory" >&2; exit 3; }; AGY_SANDBOX="$2"; shift 2 ;;
      --agy-home) [[ -n "${2:-}" ]] || { echo "--agy-home needs a directory" >&2; exit 3; }; AGY_HOME="$2"; shift 2 ;;
      --real-claude) REAL_CLAUDE=1; shift ;;
      --tap) TAP=1; shift ;;
      --real-agy) REAL_AGY=1; shift ;;
      *) echo "unknown option: $1" >&2; exit 3 ;;
    esac
  done
  [[ -z "$TAP" || -n "$REAL_CLAUDE" ]] || { echo "--tap goes with --real-claude" >&2; exit 3; }
  [[ -z "$REAL_CLAUDE" || -z "$SANDBOX" ]] || { echo "--real-claude runs on the agents' sandbox; drop --sandbox" >&2; exit 3; }
  [[ -z "$REAL_AGY" || -z "$AGY_SANDBOX$AGY_HOME" ]] || { echo "--real-agy runs on the agents' agy home; drop --agy-sandbox and --agy-home" >&2; exit 3; }
  if [[ -z "$REAL_CLAUDE" ]]; then check_claude_bin; fi
  if [[ -n "$SANDBOX" ]]; then check_sandbox --sandbox "$SANDBOX"; SANDBOX="$(absolute "$SANDBOX")"; fi
  if [[ -n "$AGY_SANDBOX" ]]; then check_sandbox --agy-sandbox "$AGY_SANDBOX"; AGY_SANDBOX="$(absolute "$AGY_SANDBOX")"; fi
  if [[ -n "$AGY_HOME" ]]; then check_sandbox --agy-home "$AGY_HOME"; AGY_HOME="$(absolute "$AGY_HOME")"; fi
fi

case "$cmd" in
  start) start ;;
  stop) stop; release_lane; release_agy_lane ;;
  # Claimed before the running copy stops, so a lane held elsewhere leaves it running.
  restart)
    if [[ -n "$REAL_CLAUDE" ]]; then claim_lane; fi
    if [[ -n "$REAL_AGY" ]]; then claim_agy_lane; fi
    build; stop; start ;;
  status)
    if alive app; then echo "running (vite :$(cat "$STATE/port"), state $STATE)"; else echo "stopped"; exit 1; fi
    ;;
  logs) tail -n "${1:-50}" "$STATE/app.log" ;;
  paths) printf 'state=%s\nconfig=%s\ncache=%s\n' "$STATE" "$CONFIG_DIR" "$CACHE_DIR" ;;
  list) list_copies ;;
  donor) donor ;;
  *) echo "usage: $0 start|stop|restart [--keep-state] [--config JSON] [--sandbox DIR] [--agy-sandbox DIR] [--agy-home DIR] [--real-claude [--tap]] [--real-agy]|status|logs [n]|paths|list|donor" >&2; exit 3 ;;
esac
