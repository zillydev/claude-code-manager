#!/usr/bin/env bash
# A hidden copy of the app for a coding agent to drive with scripts/ui (src/agent_bridge.rs),
# with its own Vite server and throwaway config dir. One per checkout:
# start|stop|restart [--sandbox DIR] [--agy-sandbox DIR] [--agy-home DIR] [--real-claude [--tap]]|status|logs|paths
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_DIR="$ROOT/crates/app"
FRONTEND_DIR="$APP_DIR/frontend"
APP_BIN="${CARGO_TARGET_DIR:-$ROOT/target}/debug/claude-code-manager-app"
# Short and per checkout: the socket path must stay under macOS's 104-byte limit.
STATE="/tmp/ccm-agent-$(printf %s "$ROOT" | shasum | cut -c1-8)"
CONFIG_DIR="$STATE/config"
SOCK="$CONFIG_DIR/agent.sock"
# Byte-identical to scripts/dev.sh's default, so this build and `make dev` share one binary.
export TAURI_CONFIG='{"build":{"devUrl":"http://localhost:5173"}}'

SANDBOX=""
AGY_SANDBOX=""
AGY_HOME=""
REAL_CLAUDE=""
TAP=""
LANE="$ROOT/scripts/real-claude.sh"

log() { printf '\033[1;35m[agent-app]\033[0m %s\n' "$*" >&2; }

alive() { [[ -f "$STATE/$1.pid" ]] && kill -0 "$(cat "$STATE/$1.pid")" 2>/dev/null; }

stop() {
  for name in app vite; do
    if alive "$name"; then
      kill "$(cat "$STATE/$name.pid")" 2>/dev/null || true
      log "stopped $name"
    fi
    rm -f "$STATE/$name.pid"
  done
  rm -f "$SOCK"
  # The contract's cleanup hook: whatever the copy's stand-ins left in its Claude sandbox.
  if [[ -f "$STATE/claude-sandbox" ]]; then
    if [[ -x "$ROOT/scripts/sandbox-cleanup" ]]; then "$ROOT/scripts/sandbox-cleanup" "$(cat "$STATE/claude-sandbox")" || true; fi
    rm -f "$STATE/claude-sandbox"
  fi
}

# Only a claim whose claimer has ended: a recording running in this worktree keeps its own.
release_lane() { "$LANE" release --idle 2>/dev/null || true; }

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
  # A start that fails before the copy runs gives the claim back.
  trap '[[ -n "${LANE_UP:-}" ]] || "$LANE" release 2>/dev/null || true' EXIT
  if ! "$LANE" status | grep -qx 'login=yes'; then
    log "the agents' sandbox ($("$LANE" path)) is not logged in; the user logs it in once"
    exit 2
  fi
  SANDBOX="$("$LANE" path)"
  export CM_CLAUDE_BIN="$bin"
  LANE_CLAIMED=1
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

# The guided and agents' sandboxes hold the user's logins: only the lane runs on one.
check_sandbox() {
  local base="${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager" root
  for root in "$base/agents" "$base/guided"; do
    if python3 -I -c 'import os, sys; a, b = (os.path.realpath(p) for p in sys.argv[1:]); sys.exit(0 if a == b or a.startswith(b + os.sep) or b.startswith(a + os.sep) else 1)' "$SANDBOX" "$root"; then
      log "--sandbox $SANDBOX overlaps $root, which only the real-claude lane (--real-claude) or the user's guided window runs on"
      exit 3
    fi
  done
}

free_port() {
  python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'
}

# The checkout of this repo (main or another worktree) that built the app most recently.
donor() {
  git -C "$ROOT" worktree list --porcelain | sed -n 's/^worktree //p' | while IFS= read -r w; do
    if [[ "$w" != "$ROOT" && -x "$w/target/debug/claude-code-manager-app" ]]; then
      printf '%s\t%s\n' "$(stat -f %m "$w/target/debug/claude-code-manager-app")" "$w"
    fi
  done | sort -rn | head -1 | cut -f2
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
    cp -c -Rp "$from/target" "$ROOT/target" 2>/dev/null || rm -rf "$ROOT/target"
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
    if [[ -n "$FLAGS" ]]; then
      log "already running: its sandbox and lane are set at start (scripts/agent-app.sh restart $FLAGS)"
      exit 3
    fi
    log "already running (scripts/agent-app.sh restart to rebuild)"
    return 0
  fi
  stop
  if [[ -n "$REAL_CLAUDE" ]]; then claim_lane; else release_lane; fi
  mkdir -p "$STATE"
  rm -rf "$CONFIG_DIR"
  mkdir -p "$CONFIG_DIR"

  build

  local port
  port="$(free_port)"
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
    if [[ "$v" == CM_TAP_* && -z "$TAP" ]]; then scrub+=(-u "$v"); fi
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
  # The lane's sessions run only under this state dir (agent_bridge::refuse_lane_cwd).
  if [[ -n "$REAL_CLAUDE" ]]; then sandbox_env+=(CM_LANE_ROOT="$STATE"); fi
  env "${scrub[@]}" "${sandbox_env[@]+"${sandbox_env[@]}"}" CM_AGENT=1 CM_DEV_URL="http://localhost:$port" CLAUDE_CODE_MANAGER_CONFIG_DIR="$CONFIG_DIR" \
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

cmd="${1:-}"
shift || true
FLAGS="$*"
if [[ "$cmd" == start || "$cmd" == restart ]]; then
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --sandbox) [[ -n "${2:-}" ]] || { echo "--sandbox needs a directory" >&2; exit 3; }; SANDBOX="$2"; shift 2 ;;
      --agy-sandbox) [[ -n "${2:-}" ]] || { echo "--agy-sandbox needs a directory" >&2; exit 3; }; AGY_SANDBOX="$2"; shift 2 ;;
      --agy-home) [[ -n "${2:-}" ]] || { echo "--agy-home needs a directory" >&2; exit 3; }; AGY_HOME="$2"; shift 2 ;;
      --real-claude) REAL_CLAUDE=1; shift ;;
      --tap) TAP=1; shift ;;
      *) echo "unknown option: $1" >&2; exit 3 ;;
    esac
  done
  [[ -z "$TAP" || -n "$REAL_CLAUDE" ]] || { echo "--tap goes with --real-claude" >&2; exit 3; }
  [[ -z "$REAL_CLAUDE" || -z "$SANDBOX" ]] || { echo "--real-claude runs on the agents' sandbox; drop --sandbox" >&2; exit 3; }
  if [[ -z "$REAL_CLAUDE" ]]; then check_claude_bin; fi
  if [[ -n "$SANDBOX" ]]; then check_sandbox; SANDBOX="$(absolute "$SANDBOX")"; fi
  if [[ -n "$AGY_SANDBOX" ]]; then AGY_SANDBOX="$(absolute "$AGY_SANDBOX")"; fi
  if [[ -n "$AGY_HOME" ]]; then AGY_HOME="$(absolute "$AGY_HOME")"; fi
fi

case "$cmd" in
  start) start ;;
  stop) stop; release_lane ;;
  # Claimed before the running copy stops, so a lane held elsewhere leaves it running.
  restart) if [[ -n "$REAL_CLAUDE" ]]; then claim_lane; fi; build; stop; start ;;
  status)
    if alive app; then echo "running (vite :$(cat "$STATE/port"), state $STATE)"; else echo "stopped"; exit 1; fi
    ;;
  logs) tail -n "${1:-50}" "$STATE/app.log" ;;
  paths) printf 'state=%s\nconfig=%s\n' "$STATE" "$CONFIG_DIR" ;;
  *) echo "usage: $0 start|stop|restart [--sandbox DIR] [--agy-sandbox DIR] [--agy-home DIR] [--real-claude [--tap]]|status|logs [n]|paths" >&2; exit 3 ;;
esac
