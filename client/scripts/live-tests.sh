#!/usr/bin/env bash
# client/scripts/live-tests.sh --budget S [TEST NAME FILTER...] (`make test-client-l4`): ccm-app's L4 walks
# (crates/ccm-app/tests/l4, every one #[ignore]d; default filter live::) through app-tests.sh, so under the window
# sampler, against the installed claude and agy on the agents' lanes (scripts/real-claude.sh, scripts/real-agy.sh). It
# refuses (exit 2) a lane that is signed out, naming the one-time login only the user runs, or held by another running
# process; claims both lanes for its own pid, which `ccm-app --live-lanes` checks it descends from, and releases them on
# any exit; and fails when the l4 target passed no test or the largest cargo `finished in` is at least S seconds. It
# spends real model turns, so it runs on demand only.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"

say() { printf '\033[1;35m[l4]\033[0m %s\n' "$*" >&2; }

if [[ "${1:-}" != --budget || ! "${2:-}" =~ ^[0-9]+(\.[0-9]+)?$ ]]; then
  echo "usage: live-tests.sh --budget S [TEST NAME FILTER...]" >&2
  exit 64
fi
BUDGET="$2"
shift 2
if [[ "$#" -eq 0 ]]; then set -- live::; fi

# shellcheck source=lanes.sh source-path=SCRIPTDIR
source "$CLIENT/scripts/lanes.sh"

lanes_scrub_env
lanes_require_login

# Built before a lane is held, so a compile error spends nothing and blocks no one.
(cd "$CLIENT" && cargo test -q -p ccm-app --locked --no-run)

LOG="$(mktemp "${TMPDIR:-/tmp}/ccm-l4.XXXXXX")"
finish() {
  local rc=$?
  lanes_release
  rm -f "$LOG"
  if [[ $rc == 0 ]]; then say "PASS"; else say "FAIL (exit $rc)"; fi
  exit "$rc"
}
trap finish EXIT
trap 'exit 130' INT TERM

lanes_claim $$
lanes_versions

# A child, never exec'd, so this shell's pid stays the ancestor the claim names.
set +e
"$CLIENT/scripts/app-tests.sh" "$@" -- --ignored --test-threads=1 --show-output 2>&1 | tee "$LOG"
status=${PIPESTATUS[0]}
set -e

# Every other target prints `running 0 tests` for an ignored-only filter, so the l4 target itself must pass a test.
# A failed run keeps its own exit code: its panic, not the count, is the diagnosis.
passed="$(awk '
  /^ *Running / { l4 = ($0 ~ /\/l4-[0-9a-f]+\)$/); next }
  l4 && /^test result: / { for (i = 2; i <= NF; i++) if ($i == "passed;") n += $(i - 1) }
  END { print n + 0 }' "$LOG")"
if [[ "$status" -eq 0 && "$passed" -lt 1 ]]; then
  say "the l4 target passed no test: ${*}"
  status=1
fi

secs="$(sed -n 's/^test result: .*finished in \([0-9.]*\)s$/\1/p' "$LOG" | sort -n | tail -1)"
if [[ -z "$secs" ]]; then
  say "no cargo test printed a finished in"
  secs="?"
  [[ "$status" -ne 0 ]] || status=1
elif [[ "$status" -eq 0 ]] && awk -v s="$secs" -v b="$BUDGET" 'BEGIN { exit !(s >= b) }'; then
  say "L4 over budget: ${secs}s >= ${BUDGET}s"
  status=1
fi
say "L4 finished in ${secs}s (budget ${BUDGET}s)"
exit "$status"
