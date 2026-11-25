#!/usr/bin/env bash
# The agents' sandbox, where agents run the real `claude` (scripts/agent-app.sh --real-claude); one holder, by worktree.
# claim [--pid PID]|release|reset|status|path
set -euo pipefail

CHECKOUT="$(cd "$(dirname "$0")/.." && pwd)"
# Fixed path: its login lives in the Keychain under it, so it is never moved.
SANDBOX="${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager/agents/claude"
HOLDER="${SANDBOX%/*}/holder"

log() { printf '\033[1;33m[real-claude]\033[0m %s\n' "$*" >&2; }

# The state dir scripts/agent-app.sh keeps for the copy of `checkout`.
copy_running() {
  local pid="/tmp/ccm-agent-$(printf %s "$1" | shasum | cut -c1-8)/app.pid"
  [[ -f "$pid" ]] && kill -0 "$(cat "$pid")" 2>/dev/null
}

# A claim is live while its holder's copy runs or the process that claimed it (a copy starting, a recording) does.
live_holder() {
  [[ -f "$HOLDER" ]] || return 1
  local holder pid
  holder="$(sed -n 1p "$HOLDER")"
  pid="$(sed -n 2p "$HOLDER")"
  [[ -n "$holder" ]] || return 1
  if copy_running "$holder" || { [[ "$pid" =~ ^[0-9]+$ ]] && kill -0 "$pid" 2>/dev/null; }; then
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

claude_here() {
  local scrub=() v
  for v in $(compgen -e); do
    if [[ "$v" == CLAUDE* ]]; then scrub+=(-u "$v"); fi
  done
  env "${scrub[@]+"${scrub[@]}"}" CLAUDE_CONFIG_DIR="$SANDBOX" claude "$@"
}

# Reads only `loggedIn`: the rest of `auth status` names the account and is never printed.
logged_in() {
  local out
  out="$(claude_here auth status 2>/dev/null)" || true
  python3 -I -c 'import json, sys; sys.exit(0 if json.loads(sys.argv[1] or "{}").get("loggedIn") is True else 1)' \
    "$out" 2>/dev/null
}

claim() {
  local pid="$PPID"
  if [[ "${1:-}" == --pid ]]; then pid="${2:?--pid needs a process id}"; fi
  [[ -d "$SANDBOX" ]] || { log "no agents' sandbox at $SANDBOX: the user logs it in once (CLAUDE_CONFIG_DIR=$SANDBOX claude auth login)"; exit 1; }
  not_held_elsewhere
  if [[ -f "$HOLDER" && "$(sed -n 1p "$HOLDER")" != "$CHECKOUT" ]]; then
    log "taking over a stale claim by $(sed -n 1p "$HOLDER")"
  fi
  printf '%s\n%s\n' "$CHECKOUT" "$pid" >"$HOLDER.tmp"
  mv "$HOLDER.tmp" "$HOLDER"
  printf '{"model": "haiku"}\n' >"$SANDBOX/settings.json"
}

release() {
  if [[ -f "$HOLDER" && "$(sed -n 1p "$HOLDER")" == "$CHECKOUT" ]]; then
    rm -f "$HOLDER"
    log "released"
  elif [[ -f "$HOLDER" ]]; then
    log "not released: held by $(sed -n 1p "$HOLDER")"
  fi
}

# Sessions go; the login (.claude.json, the Keychain item) stays.
reset() {
  not_held_elsewhere
  rm -rf "$SANDBOX/projects"
  mkdir -p "$SANDBOX/projects"
  log "emptied $SANDBOX/projects"
}

status() {
  local holder
  echo "path=$SANDBOX"
  if holder="$(live_holder)"; then echo "holder=$holder"
  elif [[ -f "$HOLDER" ]]; then echo "holder=free (stale claim by $(sed -n 1p "$HOLDER"))"
  else echo "holder=free"; fi
  if ! command -v claude >/dev/null; then echo "login=unknown (no claude on PATH)"
  elif logged_in; then echo "login=yes"
  else echo "login=no"; fi
}

case "${1:-}" in
  claim) shift; claim "$@" ;;
  release) release ;;
  reset) reset ;;
  status) status ;;
  path) printf '%s\n' "$SANDBOX" ;;
  *) echo "usage: $0 claim [--pid PID]|release|reset|status|path" >&2; exit 3 ;;
esac
