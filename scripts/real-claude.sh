#!/usr/bin/env bash
# The agents' sandbox, where agents run the real `claude` (scripts/record); one holder, by worktree.
# claim [--pid PID]|release [--idle]|reset|status|holder|path
set -euo pipefail

CHECKOUT="$(cd "$(dirname "$0")/.." && pwd)"
# Fixed path: its login lives in the Keychain under it, so it is never moved.
LANE_SANDBOX="${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager/agents/claude"
LANE_HOLDER="${LANE_SANDBOX%/*}/holder"
LANE_LOGIN="CLAUDE_CONFIG_DIR=$LANE_SANDBOX claude auth login"
LANE_APART=("$LANE_SANDBOX")
LANE_GUARDED=(.claude)

log() { printf '\033[1;33m[real-claude]\033[0m %s\n' "$*" >&2; }

# shellcheck source=scripts/lane-lib.sh
source "$CHECKOUT/scripts/lane-lib.sh"

claim() {
  lane_claim "$@"
  printf '{"model": "haiku"}\n' >"$LANE_SANDBOX/settings.json"
}

# Sessions go; the login (.claude.json, the Keychain item) stays.
reset() {
  sandbox_apart
  not_held_elsewhere
  rm -rf "$LANE_SANDBOX/projects"
  mkdir -p "$LANE_SANDBOX/projects"
  log "emptied $LANE_SANDBOX/projects"
}

status() {
  echo "path=$LANE_SANDBOX"
  echo "holder=$(lane_holder)"
  sandbox_apart
  if ! command -v claude >/dev/null; then echo "login=unknown (no claude on PATH)"
  elif logged_in "$LANE_SANDBOX"; then echo "login=yes"
  else echo "login=no"; fi
}

case "${1:-}" in
  claim) shift; claim "$@" ;;
  release) lane_release "${2:-}" ;;
  reset) reset ;;
  status) status ;;
  holder) lane_holder ;;
  path) printf '%s\n' "$LANE_SANDBOX" ;;
  *) echo "usage: $0 claim [--pid PID]|release [--idle]|reset|status|holder|path" >&2; exit 3 ;;
esac
