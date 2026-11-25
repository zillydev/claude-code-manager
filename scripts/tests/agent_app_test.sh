#!/usr/bin/env bash
# scripts/agent-app.sh's guards and lane releases, run from a scratch checkout (its own state dir) with stub
# `claude` and `cargo`, so no copy starts.
set -euo pipefail

SCRIPTS="$(cd "$(dirname "$0")/.." && pwd)"
TMPS=()
SLEEPERS=()

for v in $(compgen -e); do
  if [[ "$v" == CLAUDE* || "$v" == CM_* || "$v" == CCM_* ]]; then unset "$v"; fi
done
unset XDG_CONFIG_HOME
BASE_PATH="$PATH"

cleanup() {
  local d p
  for p in "${SLEEPERS[@]+"${SLEEPERS[@]}"}"; do kill "$p" 2>/dev/null || true; done
  for d in "${TMPS[@]+"${TMPS[@]}"}"; do rm -rf "$d"; done
}

fail() { printf 'FAIL %s: %s\n' "${FUNCNAME[1]}" "$*" >&2; exit 1; }

sleeper() {
  sleep 600 &
  SLEEPERS+=($!)
  SLEEPER=$!
}

# A checkout holding only the scripts, a logged-in agents' sandbox, and a `cargo` that fails the build.
fixture() {
  HOME="$(mktemp -d)"
  TMPS+=("$HOME")
  export HOME
  CO="$HOME/checkout"
  APP="$CO/scripts/agent-app.sh"
  SB="$HOME/.config/claude-code-manager/agents/claude"
  HOLDER="$HOME/.config/claude-code-manager/agents/holder"
  STATE="/tmp/ccm-agent-$(printf %s "$CO" | shasum | cut -c1-8)"
  TMPS+=("$STATE")
  mkdir -p "$CO/scripts" "$CO/target" "$CO/crates/app/frontend/node_modules/.bin" "$SB" "$HOME/bin"
  cp "$SCRIPTS/agent-app.sh" "$SCRIPTS/real-claude.sh" "$SCRIPTS/sandbox-lib.sh" "$CO/scripts/"
  printf '#!/bin/sh\n' >"$CO/crates/app/frontend/node_modules/.bin/vite"
  printf '#!/bin/sh\necho "{\\"loggedIn\\": true}"\n' >"$HOME/bin/claude"
  printf '#!/bin/sh\nexit 1\n' >"$HOME/bin/cargo"
  chmod +x "$CO/crates/app/frontend/node_modules/.bin/vite" "$HOME/bin/claude" "$HOME/bin/cargo"
  PATH="$HOME/bin:$BASE_PATH"
}

exit_of() {
  local rc=0
  "$@" >/dev/null 2>&1 || rc=$?
  echo "$rc"
}

claude_bin_is_the_stand_in_only() {
  fixture
  [[ "$(CM_CLAUDE_BIN=/bin/echo exit_of "$APP" start)" == 3 ]] || fail "another program"
  printf '#!/bin/sh\n' >"$CO/scripts/claude-tap"
  chmod +x "$CO/scripts/claude-tap"
  [[ "$(CM_CLAUDE_BIN="$CO/scripts/claude-tap" CM_TAP_BIN=/bin/echo exit_of "$APP" start --sandbox "$HOME/sb")" == 3 ]] ||
    fail "the tap without the lane"
  printf '#!/bin/sh\n' >"$CO/scripts/fake-claude"
  chmod +x "$CO/scripts/fake-claude"
  [[ "$(CM_CLAUDE_BIN="$CO/scripts/fake-claude" exit_of "$APP" start --sandbox "$HOME/sb")" == 1 ]] ||
    fail "the stand-in was not taken up to the build"
  echo "ok claude_bin_is_the_stand_in_only"
}

flags_that_contradict_or_reach_a_login_are_refused() {
  fixture
  local base="$HOME/.config/claude-code-manager"
  [[ "$(exit_of "$APP" start --tap)" == 3 ]] || fail "--tap alone"
  [[ "$(exit_of "$APP" start --real-claude --sandbox "$HOME/sb")" == 3 ]] || fail "--real-claude with --sandbox"
  [[ "$(exit_of "$APP" start --sandbox "$SB")" == 3 ]] || fail "the agents' sandbox"
  [[ "$(exit_of "$APP" start --sandbox "$base/guided/claude")" == 3 ]] || fail "the guided sandbox"
  [[ "$(exit_of "$APP" start --sandbox "$base")" == 3 ]] || fail "around both"
  ln -s "$SB" "$HOME/link"
  [[ "$(exit_of "$APP" start --sandbox "$HOME/link")" == 3 ]] || fail "a link to the agents' sandbox"
  [[ ! -e "$HOLDER" ]] || fail "claimed while refusing"
  echo "ok flags_that_contradict_or_reach_a_login_are_refused"
}

stop_releases_only_an_ended_claimer() {
  fixture
  printf '%s\n999999\nnever\n' "$CO" >"$HOLDER"
  "$APP" stop >/dev/null 2>&1
  [[ ! -e "$HOLDER" ]] || fail "kept a claim whose claimer ended"
  sleeper
  printf '%s\n%s\n%s\n' "$CO" "$SLEEPER" "$(ps -o lstart= -p "$SLEEPER" | sed 's/^ *//')" >"$HOLDER"
  "$APP" stop >/dev/null 2>&1
  [[ -e "$HOLDER" ]] || fail "released a recording's claim"
  echo "ok stop_releases_only_an_ended_claimer"
}

a_failed_lane_start_gives_the_claim_back() {
  fixture
  [[ "$(exit_of "$APP" restart --real-claude)" == 1 ]] || fail "the stub build did not fail"
  [[ ! -e "$HOLDER" ]] || fail "the claim outlived the failed start: $(cat "$HOLDER")"
  echo "ok a_failed_lane_start_gives_the_claim_back"
}

a_running_copy_takes_no_new_flags() {
  fixture
  mkdir -p "$STATE"
  sleeper
  echo "$SLEEPER" >"$STATE/app.pid"
  [[ "$(exit_of "$APP" start --sandbox "$HOME/sb")" == 3 ]] || fail "a sandbox for a running copy"
  [[ "$(exit_of "$APP" start --real-claude)" == 3 ]] || fail "the lane for a running copy"
  [[ "$(exit_of "$APP" start)" == 0 ]] || fail "a plain start"
  [[ ! -e "$HOLDER" ]] || fail "claimed for a running copy"
  echo "ok a_running_copy_takes_no_new_flags"
}

for t in claude_bin_is_the_stand_in_only flags_that_contradict_or_reach_a_login_are_refused \
  stop_releases_only_an_ended_claimer a_failed_lane_start_gives_the_claim_back a_running_copy_takes_no_new_flags; do
  (trap cleanup EXIT; "$t")
done
echo "all ok"
