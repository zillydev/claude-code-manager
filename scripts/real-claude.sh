#!/usr/bin/env bash
# The agents' sandbox, where agents run the real `claude` (scripts/agent-app.sh --real-claude); one holder, by worktree.
# claim [--pid PID]|release [--idle]|reset|status|holder|path
set -euo pipefail

CHECKOUT="$(cd "$(dirname "$0")/.." && pwd)"
# Fixed path: its login lives in the Keychain under it, so it is never moved.
SANDBOX="${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager/agents/claude"
HOLDER="${SANDBOX%/*}/holder"

# shellcheck source=scripts/sandbox-lib.sh
source "$CHECKOUT/scripts/sandbox-lib.sh"

log() { printf '\033[1;33m[real-claude]\033[0m %s\n' "$*" >&2; }

# Whether the agent copy of `checkout` runs on this sandbox: its pid (scripts/agent-app.sh's state dir) is alive
# and its recorded Claude sandbox is this one.
copy_running() {
  local state
  state="/tmp/ccm-agent-$(printf %s "$1" | shasum | cut -c1-8)"
  [[ -f "$state/app.pid" ]] && kill -0 "$(cat "$state/app.pid")" 2>/dev/null &&
    [[ -f "$state/claude-sandbox" && "$(cat "$state/claude-sandbox")" == "$SANDBOX" ]]
}

started() { ps -o lstart= -p "$1" 2>/dev/null | sed 's/^ *//'; }

# The process that claimed, still running: its pid alive with the start time recorded, so a reused pid does not count.
claimer_running() {
  local pid since
  pid="$(sed -n 2p "$HOLDER")"
  since="$(sed -n 3p "$HOLDER")"
  [[ "$pid" =~ ^[0-9]+$ && -n "$since" && "$(started "$pid")" == "$since" ]]
}

live_holder() {
  [[ -f "$HOLDER" ]] || return 1
  local holder
  holder="$(sed -n 1p "$HOLDER")"
  [[ -n "$holder" ]] || return 1
  if copy_running "$holder" || claimer_running; then
    printf '%s\n' "$holder"
    return 0
  fi
  return 1
}

# Refuses (exit 2) while another worktree holds a live claim.
not_held_elsewhere() {
  local holder
  if holder="$(live_holder)" && [[ "$holder" != "$CHECKOUT" ]]; then
    log "the agents' sandbox is held by $holder; it must finish (scripts/real-claude.sh release there) first"
    exit 2
  fi
}

claim() {
  local pid="$PPID" tmp
  if [[ "${1:-}" == --pid ]]; then pid="${2:?--pid needs a process id}"; fi
  [[ -d "$SANDBOX" ]] || { log "no agents' sandbox at $SANDBOX: the user logs it in once (CLAUDE_CONFIG_DIR=$SANDBOX claude auth login)"; exit 1; }
  lock "$HOLDER.lock"
  not_held_elsewhere
  if [[ -f "$HOLDER" && "$(sed -n 1p "$HOLDER")" != "$CHECKOUT" ]]; then
    log "taking over a stale claim by $(sed -n 1p "$HOLDER")"
  fi
  tmp="$HOLDER.$$.tmp"
  printf '%s\n%s\n%s\n' "$CHECKOUT" "$pid" "$(started "$pid")" >"$tmp"
  mv "$tmp" "$HOLDER"
  unlock "$HOLDER.lock"
  printf '{"model": "haiku"}\n' >"$SANDBOX/settings.json"
}

# --idle: only while the process that claimed is gone, so a recording in this worktree keeps its claim.
release() {
  [[ -f "$HOLDER" ]] || return 0
  if [[ "$(sed -n 1p "$HOLDER")" != "$CHECKOUT" ]]; then
    log "not released: held by $(sed -n 1p "$HOLDER")"
    return 0
  fi
  if [[ "${1:-}" == --idle ]] && claimer_running && [[ "$(sed -n 2p "$HOLDER")" != "$PPID" ]]; then
    return 0
  fi
  rm -f "$HOLDER"
  log "released"
}

# Sessions go; the login (.claude.json, the Keychain item) stays.
reset() {
  not_held_elsewhere
  rm -rf "$SANDBOX/projects"
  mkdir -p "$SANDBOX/projects"
  log "emptied $SANDBOX/projects"
}

holder() {
  local holder
  if holder="$(live_holder)"; then echo "$holder"
  elif [[ -f "$HOLDER" ]]; then echo "free (stale claim by $(sed -n 1p "$HOLDER"))"
  else echo "free"; fi
}

status() {
  echo "path=$SANDBOX"
  echo "holder=$(holder)"
  if ! command -v claude >/dev/null; then echo "login=unknown (no claude on PATH)"
  elif logged_in "$SANDBOX"; then echo "login=yes"
  else echo "login=no"; fi
}

case "${1:-}" in
  claim) shift; claim "$@" ;;
  release) release "${2:-}" ;;
  reset) reset ;;
  status) status ;;
  holder) holder ;;
  path) printf '%s\n' "$SANDBOX" ;;
  *) echo "usage: $0 claim [--pid PID]|release [--idle]|reset|status|holder|path" >&2; exit 3 ;;
esac
