#!/usr/bin/env bash
# scripts/orch-live.sh [TEST NAME FILTER...] (`make test-live`, after the client's live tests): crates/orch's live tests
# (tests/live) on the installed claude, agy and codex, with the sign-ins client/scripts/live-tests.sh hands its own
# (client/scripts/live-signins.sh), every test in its own sandbox under one run folder that goes when the run ends. It
# fails when a process group or a session a test recorded outlives the run. Real model turns, so it runs on demand
# only; the Makefile's `ran` assertion fails it when a test it names did not run.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
CLIENT="$ROOT/client"

say() { printf '\033[1;35m[orch-live]\033[0m %s\n' "$*" >&2; }
# shellcheck source=../client/scripts/live-signins.sh
source "$CLIENT/scripts/live-signins.sh"

live_signins
RUN="$(mktemp -d "$TMPDIR/ccm-orch-live.XXXXXX")"
mkdir "$RUN/groups" "$RUN/sessions"

finish() {
  local rc=$? left tries=0
  # A test's daemon ends with its process, and its CLIs' groups with their watchdogs a moment later: about 5 s.
  left="$(live_leaks "$RUN")"
  while [[ -n "$left" && $tries -lt 25 ]]; do
    sleep 0.2
    tries=$((tries + 1))
    left="$(live_leaks "$RUN")"
  done
  if [[ -n "$left" ]]; then
    say "processes outlived the tests:"
    printf '%s\n' "$left" >&2
    [[ $rc -ne 0 ]] || rc=1
  fi
  rm -rf "$RUN"
  if [[ $rc == 0 ]]; then say "PASS"; else say "FAIL (exit $rc)"; fi
  exit "$rc"
}
trap finish EXIT
trap 'exit 130' INT TERM

live_versions "$RUN"
export CCM_LIVE_RUN="$RUN"
cd "$ROOT"
scripts/own-target.sh .
# Built first, so a compile error spends no model turn.
cargo build -q -p claude-code-manager-cli --locked
export CCM_SHIM_TEST_EXE="${CARGO_TARGET_DIR:-$ROOT/target}/debug/ccm"
cargo test -q -p claude-code-manager-orch --locked --test live --no-run
cargo test -p claude-code-manager-orch --locked --test live -- --ignored --nocapture ${1+"$@"}
