#!/usr/bin/env bash
# `make dev`: Vite + the debug app, relaunched whenever it exits with
# RELAUNCH_CODE (its Develop → Rebuild & Relaunch, after a successful build).
# Nothing watches files, so edits never restart the window on their own.
set -euo pipefail

# A window that takes focus over the user's own desktop, so only the user's own terminal starts it. No override:
# an agent would set it.
why=""
if [[ -n "${CLAUDE_CODE_SESSION_ID+x}" ]]; then why="CLAUDE_CODE_SESSION_ID is set"
elif [[ -n "${CLAUDE_CODE_CHILD_SESSION+x}" ]]; then why="CLAUDE_CODE_CHILD_SESSION is set"
elif [[ ! -t 0 ]]; then why="stdin is not a terminal"; fi
if [[ -n "$why" ]]; then
  {
    echo "[dev] refusing to start ($why): make dev opens a visible window on the real ~/.claude and"
    echo "[dev] ~/.gemini (make dev-guided on the guided sandbox), so both run only from the user's own terminal."
    echo "[dev] Agents use the hidden copy instead: scripts/agent-app.sh start, driven with scripts/ui."
  } >&2
  exit 1
fi

if [[ "${GUIDED:-}" == 1 ]]; then
  for v in $(compgen -e); do
    if [[ "$v" == CLAUDE* || "$v" == CCM_AGY_* ]]; then unset "$v"; fi
  done
  guided="$(dirname "$0")/guided.sh"
  "$guided" login-check --login || exit 1
  # Again before each launch: a reset since the last one names a new data store.
  guided_env() {
    local out
    # Captured first: a failure inside `eval "$(...)"` would not trip set -e.
    out="$("$guided" env)" || { echo "[dev] guided.sh env failed" >&2; exit 1; }
    eval "$out"
    if [[ -z "${CLAUDE_CONFIG_DIR:-}" || -z "${CLAUDE_CODE_MANAGER_CONFIG_DIR:-}" || -z "${CCM_AGY_ROOT:-}" || -z "${CM_DATA_STORE:-}" || "${CM_GUIDED:-}" != 1 ]]; then
      echo "[dev] guided env incomplete; refusing to start on the real config" >&2
      exit 1
    fi
  }
  guided_env
  guided_owner="$(cat "$("$guided" paths | sed -n 's/^root=//p')/owner" 2>/dev/null || true)"
  if [[ -n "$guided_owner" && "$guided_owner" != "$(cd "$(dirname "$0")/.." && pwd)" ]]; then
    echo "[dev] warning: the guided sandbox is owned by $guided_owner" >&2
  fi
  # TAURI_CONFIG must stay the 5173 string; the real port goes via CM_DEV_URL.
  PORT=5173
  GUIDED_PORT="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')"
fi

PORT="${PORT:-5173}"
RELAUNCH_CODE=75 # dev_reload::RELAUNCH_EXIT_CODE
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_DIR="$ROOT/crates/app"
FRONTEND_DIR="$APP_DIR/frontend"
APP_BIN="${CARGO_TARGET_DIR:-$ROOT/target}/debug/claude-code-manager-app"

export CM_PORT="$PORT"
# Must match byte-for-byte between builds, or tauri-build reruns and the app
# crate recompiles; the app's own rebuild inherits this exact value.
export TAURI_CONFIG="{\"build\":{\"devUrl\":\"http://localhost:$PORT\"}}"
export CM_DEV_LAUNCHER=1

# Guided Vite gets its own port; TAURI_CONFIG above keeps $PORT, the app learns the real one from CM_DEV_URL.
if [[ -n "${GUIDED_PORT:-}" ]]; then
  PORT="$GUIDED_PORT"
  export CM_PORT="$PORT" CM_DEV_URL="http://localhost:$PORT"
fi

vite_pid=""
app_pid=""
cleanup() {
  if [[ -n "$app_pid" ]]; then kill "$app_pid" 2>/dev/null || true; fi
  if [[ -n "$vite_pid" ]]; then kill "$vite_pid" 2>/dev/null || true; fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM

log() { printf '\033[1;36m[dev]\033[0m %s\n' "$*"; }

if [[ ! -x "$FRONTEND_DIR/node_modules/.bin/vite" ]]; then
  log "installing frontend dependencies"
  npm --prefix "$FRONTEND_DIR" install
fi

# exec so the pid is vite itself, not a wrapper that would outlive a kill.
(cd "$FRONTEND_DIR" && exec node_modules/.bin/vite) &
vite_pid=$!

log "waiting for vite on :$PORT"
for _ in $(seq 120); do
  if ! kill -0 "$vite_pid" 2>/dev/null; then
    log "vite exited (port $PORT in use? try: make dev PORT=5174)"
    exit 1
  fi
  if curl -s -o /dev/null "http://localhost:$PORT"; then break; fi
  sleep 0.5
done

log "building"
(cd "$APP_DIR" && cargo build)

while true; do
  if [[ "${GUIDED:-}" == 1 ]]; then guided_env; fi
  (cd "$APP_DIR" && exec "$APP_BIN") &
  app_pid=$!
  code=0
  wait "$app_pid" || code=$?
  app_pid=""
  if [[ "$code" -ne "$RELAUNCH_CODE" ]]; then
    exit "$code"
  fi
  log "relaunching"
done
