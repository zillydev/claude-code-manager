#!/usr/bin/env bash
# client/scripts/real-lane-tests.sh [TEST NAME FILTER...] (`make smoke-real-core`): ccm-core's opt-in real-lane tests
# (crates/ccm-core/tests/integration, every one #[ignore]d) against the installed claude and agy on the agents' lanes
# (scripts/real-claude.sh, scripts/real-agy.sh), never the user's own ~/.claude or ~/.gemini. It refuses (exit 2) a lane
# that is signed out, naming the one-time login only the user runs, or held by another running process; claims both
# lanes for its own pid, which every test checks it descends from (ccm_core::real::lanes::claimed), and releases them on
# any exit; and fails when no test ran, or a process group a test ran or a process naming a test session outlives the
# run. It spends real model turns, so it runs on demand only.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"

say() { printf '\033[1;35m[real-lane]\033[0m %s\n' "$*" >&2; }

# shellcheck source=lanes.sh source-path=SCRIPTDIR
source "$CLIENT/scripts/lanes.sh"

lanes_scrub_env
lanes_require_login

cd "$CLIENT"
# Built before a lane is held, so a compile error spends nothing and blocks no one.
cargo test -q -p ccm-core --locked --test integration --no-run

RUN="$(mktemp -d "${TMPDIR:-/tmp}/ccm-real-lane.XXXXXX")"
: >"$RUN/sessions"
: >"$RUN/groups"

finish() {
  local rc=$? left
  left="$(lanes_leaks "$RUN")"
  if [[ -n "$left" ]]; then
    say "processes outlived the tests:"
    printf '%s\n' "$left" >&2
    rc=1
  fi
  lanes_release
  rm -rf "$RUN"
  if [[ $rc == 0 ]]; then say "PASS"; else say "FAIL (exit $rc)"; fi
  exit "$rc"
}
trap finish EXIT
trap 'exit 130' INT TERM

lanes_claim $$
lanes_versions

export CCM_REAL_RUN="$RUN"
# A child, never exec'd, so this shell's pid stays the ancestor the claim names.
set +e
cargo test -p ccm-core --locked --test integration -- --ignored --test-threads=1 --nocapture "$@" 2>&1 | tee "$RUN/log"
status=${PIPESTATUS[0]}
set -e
# A filter that matches nothing would otherwise pass without spending a turn.
if grep -q '^running 0 tests' "$RUN/log"; then
  say "no test matched: ${*:-(no filter)}"
  status=1
fi
exit "$status"
