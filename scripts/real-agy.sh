#!/usr/bin/env bash
# The agents' agy home, where agents run the real `agy` (client/scripts/live-tests.sh, store fixtures); one holder, by
# worktree.
# login|claim [--pid PID]|release [--idle]|reset|status|holder|path|root
set -euo pipefail

CHECKOUT="$(cd "$(dirname "$0")/.." && pwd)"
# agy keeps everything under $HOME/.gemini. Under another HOME macOS finds no login Keychain, so forcing file token
# storage keeps this home's sign-in in a file inside it without macOS popping up "Keychain Not Found" dialogs and
# never reads or writes the user's own Keychain item.
LANE_SANDBOX="${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager/agents/agy-home"
LANE_HOLDER="${LANE_SANDBOX%/*}/agy-holder"
LANE_LOGIN="$CHECKOUT/scripts/real-agy.sh login"
ROOT="$LANE_SANDBOX/.gemini/antigravity-cli"
# The home and the root inside it, which a link of its own could point into the real ~/.gemini.
LANE_APART=("$LANE_SANDBOX" "$ROOT")
LANE_GUARDED=(.gemini .claude)

log() { printf '\033[1;36m[real-agy]\033[0m %s\n' "$*" >&2; }

# shellcheck source=scripts/lane-lib.sh
source "$CHECKOUT/scripts/lane-lib.sh"

# `agy` under this home, with none of the launching shell's agy, Gemini or Claude variables (an API key would sign
# it in another way).
sandbox_agy() {
  local scrub=() v
  for v in $(compgen -e); do
    if [[ "$v" == AGY_* || "$v" == GEMINI_* || "$v" == ANTIGRAVITY_* || "$v" == CLAUDE* ]]; then scrub+=(-u "$v"); fi
  done
  env "${scrub[@]+"${scrub[@]}"}" HOME="$LANE_SANDBOX" AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1 agy "$@"
}

# The user signs this home in once, in their own terminal: agy shows a Google sign-in link and takes the code back.
login() {
  sandbox_apart
  mkdir -p "$LANE_SANDBOX/workspace"
  cd "$LANE_SANDBOX/workspace"
  log "signing in agy under $LANE_SANDBOX; exit agy (/exit) once it is signed in"
  sandbox_agy
}

# `agy models` answers without running a model; signed out it says "Please sign in". Bounded: it never waits on input.
logged_in() {
  local out
  out="$(cd "$LANE_SANDBOX" && perl -e 'alarm shift; exec @ARGV' 30 bash -c "$(declare -f sandbox_agy); LANE_SANDBOX='$LANE_SANDBOX' sandbox_agy models" </dev/null 2>&1)" || return 1
  [[ "$out" != *"sign in"* ]]
}

# The lane runs the cheapest model; the rest of the home's settings (trusted folders) stay.
claim() {
  lane_claim "$@"
  mkdir -p "$ROOT"
  python3 -I -c 'import json, os, sys
path = sys.argv[1]
try:
    settings = json.load(open(path))
except (OSError, ValueError):
    settings = {}
settings["model"] = "Gemini 3.8 Flash (Low)"
with open(path + ".tmp", "w") as f:
    json.dump(settings, f, indent=2)
os.replace(path + ".tmp", path)' "$ROOT/settings.json"
}

# Sessions go; the sign-in, settings and onboarding stay.
reset() {
  sandbox_apart
  not_held_elsewhere
  local p
  for p in conversations brain annotations implicit presence persistent_terminals scratch history.jsonl \
    conversation_summaries.db conversation_summaries.db-wal conversation_summaries.db-shm jetbox_summaries_proto.pb \
    cache/last_conversations.json cache/conversation_metadata.json; do
    rm -rf "${ROOT:?}/$p"
  done
  rm -rf "$LANE_SANDBOX/workspace"
  mkdir -p "$ROOT/conversations"
  log "emptied the sessions under $ROOT"
}

status() {
  echo "path=$LANE_SANDBOX"
  echo "holder=$(lane_holder)"
  sandbox_apart
  if ! command -v agy >/dev/null; then echo "login=unknown (no agy on PATH)"
  elif [[ ! -d "$ROOT" ]]; then echo "login=no"
  elif logged_in; then echo "login=yes"
  else echo "login=no"; fi
}

case "${1:-}" in
  login) login ;;
  claim) shift; claim "$@" ;;
  release) lane_release "${2:-}" ;;
  reset) reset ;;
  status) status ;;
  holder) lane_holder ;;
  path) printf '%s\n' "$LANE_SANDBOX" ;;
  root) printf '%s\n' "$ROOT" ;;
  *) echo "usage: $0 login|claim [--pid PID]|release [--idle]|reset|status|holder|path|root" >&2; exit 3 ;;
esac
