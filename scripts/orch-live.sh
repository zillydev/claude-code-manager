#!/usr/bin/env bash
# scripts/orch-live.sh [TEST NAME FILTER...] (`make test-live`, after the client's live tests): crates/orch's live tests
# (tests/live) on the installed claude, agy, codex and opencode, with the sign-ins client/scripts/live-tests.sh hands its own
# (client/scripts/live-signins.sh), every test in its own sandbox under one run folder that goes when the run ends. It
# fails when a process group or a session a test recorded, or a process with a file of the run open, outlives the run. Real model turns, so it runs on demand
# only; the Makefile's `ran` assertion fails it when a test it names did not run.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=cool.sh
source "$ROOT/scripts/cool.sh"
CLIENT="$ROOT/client"

say() { printf '\033[1;35m[orch-live]\033[0m %s\n' "$*" >&2; }
# shellcheck source=../client/scripts/live-signins.sh
source "$CLIENT/scripts/live-signins.sh"

live_signins
live_run ccm-orch-live

finish() {
  local rc=$?
  # A test's daemon ends with its process, and its CLIs' groups with their watchdogs a moment later: about 5 s.
  live_settle 25 0.2 || [[ $rc -ne 0 ]] || rc=1
  rm -rf "$RUN"
  if [[ $rc == 0 ]]; then say "PASS"; else say "FAIL (exit $rc)"; fi
  exit "$rc"
}
trap finish EXIT
trap 'exit 130' INT TERM

live_versions
cd "$ROOT"
scripts/own-target.sh .
# Built first, so a compile error spends no model turn.
cargo build -q -p claude-code-manager-cli --locked
export CCM_SHIM_TEST_EXE="${CARGO_TARGET_DIR:-$ROOT/target}/debug/ccm"
cargo test -q -p claude-code-manager-orch --locked --test live --no-run
cargo test -p claude-code-manager-orch --locked --test live -- --ignored --nocapture ${1+"$@"}
