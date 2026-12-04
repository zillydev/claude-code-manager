#!/usr/bin/env bash
# client/scripts/tests/pyramid_test.sh: pyramid.sh on canned cargo logs. --parse-only sums each layer (Doc-tests and
# the integration target included), takes L4's largest `finished in`, fails a target with no layer, a total at or over
# the budget and a missing log, and skips L4 with --offline. A full run on a scratch copy of client/scripts, with stub
# cargo, window-sampler.sh, app-tests.sh and live-tests.sh, never reaches live-tests.sh once a target has no layer.
# Nothing real runs: no cargo, no app, no model turn.
set -Eeuo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/pyramid-test.XXXXXX")"
TMP="$(cd "$TMP" && pwd -P)"
trap 'rc=$?; rm -rf "$TMP"; exit $rc' EXIT
fail() { echo "pyramid_test: $*" >&2; exit 1; }
trap 'echo "pyramid_test: line $LINENO exited $?" >&2' ERR

# L1 0.75 + 0.05, L2 3.25 + 0.40 + 1.50 + 0.20, in-process L3 4.00 + 12.50 + 0.00 + 0.10.
cat >"$TMP/inproc.log" <<'LOG'
     Running unittests src/lib.rs (target/debug/deps/ccm_core-0a1b2c3d4e5f6071)
test result: ok. 120 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 3.25s
     Running tests/integration/main.rs (target/debug/deps/integration-1122334455667788)
test result: ok. 4 passed; 0 failed; 10 ignored; 0 measured; 0 filtered out; finished in 0.40s
     Running tests/offline/main.rs (target/debug/deps/offline-99aabbccddeeff00)
test result: ok. 40 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.50s
     Running unittests src/lib.rs (/Users/x/client/target/debug/deps/ccm_domain-abcdef0123456789)
test result: ok. 300 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.75s
     Running unittests src/lib.rs (target/debug/deps/ccm_ui-0123456789abcdef)
test result: ok. 500 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.00s
     Running tests/l3/main.rs (target/debug/deps/l3-fedcba9876543210)
test result: ok. 200 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 12.50s
     Running tests/perf/main.rs (target/debug/deps/perf-00112233aabbccdd)
test result: ok. 0 passed; 0 failed; 5 ignored; 0 measured; 0 filtered out; finished in 0.00s
   Doc-tests ccm_core
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.20s
   Doc-tests ccm_domain
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.05s
   Doc-tests ccm_ui
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
window-sampler: samples=900 windows=0 launchservices=0 front-changed=no
LOG
{
  cat "$TMP/inproc.log"
  echo "     Running tests/newthing/main.rs (target/debug/deps/newthing-abcdabcdabcdabcd)"
  echo "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s"
} >"$TMP/unknown.log"
# The binary's L3: 0.01 + 0.30 + 9.69.
cat >"$TMP/app.log" <<'LOG'
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 30 filtered out; finished in 0.01s
     Running unittests src/main.rs (target/debug/deps/ccm_app-1111111111111111)
test result: ok. 31 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.30s
     Running tests/l3/main.rs (target/debug/deps/l3-2222222222222222)
test result: ok. 25 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 9.69s
window-sampler: samples=300 windows=0 launchservices=0 front-changed=no
LOG
echo "check-structure: ok" >"$TMP/silent.log"
# L4: the largest, 38.40.
cat >"$TMP/live.log" <<'LOG'
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 31 filtered out; finished in 0.00s
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out; finished in 38.40s
window-sampler: samples=500 windows=0 launchservices=0 front-changed=no
LOG

# Runs pyramid.sh (the scratch copy when SCRATCH is set) with ARGS; its output lands in $out.
pyramid() {
  local rc=0 script="$CLIENT/scripts/pyramid.sh"
  if [[ -n "${SCRATCH:-}" ]]; then script="$TMP/client/scripts/pyramid.sh"; fi
  rm -f "$TMP/calls"
  PATH="$TMP/bin:$PATH" bash "$script" "$@" >"$TMP/out" 2>&1 </dev/null || rc=$?
  out="$(cat "$TMP/out")"
  return "$rc"
}
expect_exit() {
  local want="$1" rc=0
  shift
  pyramid "$@" || rc=$?
  [[ "$rc" == "$want" ]] || fail "pyramid.sh $* exited $rc, not $want: $out"
}
says() { grep -qF -- "$1" <<<"$out" || fail "no \"$1\" in: $out"; }
once() {
  local n
  n="$(grep -cF -- "$1" <<<"$out" || true)"
  [[ "$n" == 1 ]] || fail "\"$1\" printed $n times, not once: $out"
}

expect_exit 0 --budget 120 --parse-only "$TMP/inproc.log" "$TMP/app.log" "$TMP/live.log"
says "pyramid: L1 0.80s, L2 offline 5.35s, L3 26.60s (in-process 16.60s + binary 10.00s), L4 38.40s, total 71.15s (budget 120s)"
says "window-sampler: samples=500"

expect_exit 1 --budget 71.15 --parse-only "$TMP/inproc.log" "$TMP/app.log" "$TMP/live.log"
says "pyramid: FAILED: total 71.15s is at or over the 71.15s budget"

expect_exit 0 --budget 40 --offline --parse-only "$TMP/inproc.log" "$TMP/app.log" "$TMP/live.log"
says "L4 skipped, total 32.75s (budget 40s)"

expect_exit 1 --budget 120 --parse-only "$TMP/unknown.log" "$TMP/app.log" "$TMP/live.log"
says 'test target "newthing" has no layer'
once "pyramid: FAILED: a test target has no layer"

expect_exit 1 --budget 120 --parse-only "$TMP/inproc.log" "$TMP/silent.log"
says "pyramid: FAILED: app-tests.sh printed no finished in"

expect_exit 2 --budget 120 --parse-only "$TMP/inproc.lgo" "$TMP/app.log"
says "no log $TMP/inproc.lgo"
expect_exit 2 --budget 120 --parse-only "$TMP/inproc.log" "$TMP/app.log" "$TMP/live.lgo"
expect_exit 2 --budget 120 --parse-only "$TMP/inproc.log"

# A full run on stubs: each one notes its call, then prints its STUB_* log.
mkdir -p "$TMP/client/scripts" "$TMP/bin"
cp "$CLIENT/scripts/pyramid.sh" "$TMP/client/scripts/"
printf '#!/bin/sh\necho "cargo $*" >>"%s/calls"\n' "$TMP" >"$TMP/bin/cargo"
for stub in window-sampler:STUB_INPROC app-tests:STUB_APP live-tests:STUB_LIVE; do
  printf '#!/bin/sh\necho "%s $*" >>"%s/calls"\ncat "$%s"\n' "${stub%%:*}" "$TMP" "${stub#*:}" \
    >"$TMP/client/scripts/${stub%%:*}.sh"
done
chmod +x "$TMP/bin/cargo" "$TMP/client/scripts/"*.sh
export STUB_INPROC="$TMP/inproc.log" STUB_APP="$TMP/app.log" STUB_LIVE="$TMP/live.log"

SCRATCH=1 expect_exit 0 --budget 120 --l4-budget 45
says "total 71.15s (budget 120s)"
grep -qx "live-tests --budget 45" "$TMP/calls" || fail "live-tests.sh got: $(cat "$TMP/calls")"

SCRATCH=1 expect_exit 0 --budget 120 --offline
says "L4 skipped"
! grep -q "^live-tests" "$TMP/calls" || fail "--offline ran live-tests.sh: $(cat "$TMP/calls")"

# An unmapped target fails before L4 spends real model turns on a run that cannot pass.
STUB_INPROC="$TMP/unknown.log" SCRATCH=1 expect_exit 1 --budget 120 --l4-budget 45
says 'test target "newthing" has no layer'
once "pyramid: FAILED: a test target has no layer"
! grep -qE "^(app|live)-tests" "$TMP/calls" || fail "ran on past an unmapped target: $(cat "$TMP/calls")"

echo "pyramid_test: ok"
