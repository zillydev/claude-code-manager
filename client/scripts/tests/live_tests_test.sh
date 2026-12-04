#!/usr/bin/env bash
# client/scripts/tests/live_tests_test.sh: live-tests.sh on a scratch copy of client/scripts beside stub lane scripts
# (scripts/real-claude.sh, real-agy.sh), a stub app-tests.sh that prints a canned multi-target cargo log, and stub
# cargo, claude and agy on PATH. A signed-out lane and a lane another live pid holds exit 2 before anything runs; the
# inherited CLAUDE*/ANTHROPIC_* variables never reach the tests; the l4 target must pass a test and stay under the
# budget, while a failed run keeps its own exit code; and the lanes are given back whether the tests pass or fail.
# Nothing real runs: no CLI, no model turn.
set -Eeuo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/live-tests-test.XXXXXX")"
TMP="$(cd "$TMP" && pwd -P)"
trap 'rc=$?; rm -rf "$TMP"; exit $rc' EXIT
fail() { echo "live_tests_test: $*" >&2; exit 1; }
trap 'echo "live_tests_test: line $LINENO exited $?" >&2' ERR

mkdir -p "$TMP/client/scripts" "$TMP/scripts" "$TMP/bin" "$TMP/agents/claude" "$TMP/agents/agy-home"
cp "$CLIENT/scripts/live-tests.sh" "$CLIENT/scripts/lanes.sh" "$TMP/client/scripts/"

# lanes.sh finds the lane scripts at <client>/../scripts. Each stub claims by writing the holder file the real ones do
# (checkout, pid, start), releases by noting it and removing that file, and reads as held while STUB_HOLDER_PID is set.
for cli in claude agy; do
  lane="$TMP/agents/claude" holder="$TMP/agents/holder"
  if [[ "$cli" == agy ]]; then lane="$TMP/agents/agy-home" holder="$TMP/agents/agy-holder"; fi
  cat >"$TMP/scripts/real-$cli.sh" <<STUB
#!/usr/bin/env bash
case "\$1" in
  status) echo "login=\${STUB_LOGIN:-yes}" ;;
  path) echo "$lane" ;;
  holder) if [[ -n "\${STUB_HOLDER_PID:-}" ]]; then echo "running ($TMP)"; else echo free; fi ;;
  claim) printf '%s\n%s\n%s\n' "$TMP" "\$3" start >"$holder" ;;
  release) echo "$cli" >>"$TMP/released"; rm -f "$holder" ;;
esac
STUB
  printf '#!/bin/sh\necho "%s 9.9"\n' "$cli" >"$TMP/bin/$cli"
done
printf '#!/bin/sh\nexit 0\n' >"$TMP/bin/cargo"

# Records what reached it, then prints STUB_LOG's cargo output and exits STUB_RC.
cat >"$TMP/client/scripts/app-tests.sh" <<STUB
#!/usr/bin/env bash
compgen -e | grep -E '^(CLAUDE|ANTHROPIC_)' >"$TMP/env-seen" || true
echo "\$*" >"$TMP/args"
cat "\$STUB_LOG"
exit "\${STUB_RC:-0}"
STUB
chmod +x "$TMP/scripts/"*.sh "$TMP/bin/"* "$TMP/client/scripts/"*.sh

# A cargo log over ccm-app's targets as app-tests.sh prints it: the tooling test, the bin's and l3's empty runs (every
# filter is ignored-only), then l4 running L4 tests; FINISHED is l4's `finished in`, or empty to leave every one out,
# and FAILED (default 0) is how many of l4's tests failed.
canned() {
  local l4="$1" finished="${2:+; finished in $2s}" low="${2:+; finished in 0.00s}" failed="${3:-0}" verdict=ok
  if [[ "$failed" != 0 ]]; then verdict=FAILED; fi
  {
    echo "     Running unittests src/main.rs (target/debug/deps/ccm_app-909aded68de9e39e)"
    echo "running 1 test"
    echo "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 13 filtered out$low"
    echo "     Running unittests src/main.rs (target/debug/deps/ccm_app-909aded68de9e39e)"
    echo "running 0 tests"
    echo "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 14 filtered out$low"
    echo "     Running tests/l3/main.rs (target/debug/deps/l3-51f344a0d812ffb7)"
    echo "running 0 tests"
    echo "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 17 filtered out$low"
    echo "     Running tests/l4/main.rs (target/debug/deps/l4-33266d130431af63)"
    echo "running $((l4 + failed)) tests"
    echo "test result: $verdict. $l4 passed; $failed failed; 0 ignored; 0 measured; 1 filtered out$finished"
    echo "window-sampler: samples=10 windows=0 launchservices=0 front-changed=no"
  } >"$TMP/log"
}

# Runs live-tests.sh with the inherited variables a Claude Code session carries; its output lands in $out.
live() {
  local rc=0
  rm -f "$TMP/released" "$TMP/env-seen" "$TMP/args"
  env "$@" STUB_LOG="$TMP/log" CLAUDECODE=1 ANTHROPIC_API_KEY=k CLAUDE_CONFIG_DIR=/elsewhere PATH="$TMP/bin:$PATH" \
    bash "$TMP/client/scripts/live-tests.sh" --budget 45 >"$TMP/out" 2>&1 </dev/null || rc=$?
  out="$(cat "$TMP/out")"
  return "$rc"
}
expect_exit() {
  local want="$1" rc=0
  shift
  live "$@" || rc=$?
  [[ "$rc" == "$want" ]] || fail "$* exited $rc, not $want: $out"
}
says() { grep -qF -- "$1" <<<"$out" || fail "no \"$1\" in: $out"; }
says_not() { ! grep -qF -- "$1" <<<"$out" || fail "\"$1\" in: $out"; }
released() {
  local got=""
  if [[ -f "$TMP/released" ]]; then got="$(sort "$TMP/released" | tr '\n' ' ')"; fi
  [[ "$got" == "$1" ]] || fail "released [$got], not [$1]: $out"
}
ran_tests() { [[ -f "$TMP/args" ]] || fail "app-tests.sh never ran: $out"; }
ran_no_tests() { [[ ! -f "$TMP/args" ]] || fail "app-tests.sh ran: $out"; }

canned 1 44.99
expect_exit 0
says "L4 finished in 44.99s (budget 45s)"
released "agy claude "
ran_tests
[[ "$(cat "$TMP/args")" == "live:: -- --ignored --test-threads=1 --show-output" ]] || fail "app-tests.sh got $(cat "$TMP/args")"
[[ ! -s "$TMP/env-seen" ]] || fail "inherited variables reached the tests: $(cat "$TMP/env-seen")"
[[ ! -e "$TMP/agents/holder" && ! -e "$TMP/agents/agy-holder" ]] || fail "a claim outlived the run"

canned 1 45.00
expect_exit 1
says "L4 over budget: 45.00s >= 45s"
released "agy claude "

canned 1 ""
expect_exit 1
says "no cargo test printed a finished in"
released "agy claude "

canned 0 3.10
expect_exit 1
says "the l4 target passed no test"
released "agy claude "

canned 1 12.00
expect_exit 101 STUB_RC=101
released "agy claude "

# A walk that panics keeps cargo's exit code and is not described as a filter that matched nothing or a slow run.
canned 0 50.00 1
expect_exit 101 STUB_RC=101
says_not "passed no test"
says_not "over budget"
released "agy claude "

expect_exit 2 STUB_LOGIN=no
says "log it in once"
released ""
ran_no_tests

# Another live process holds the lanes (this checkout's agent copy, or make smoke-real): taking them over would pull them
# from under it, so the run stops naming it and gives back nothing it never claimed.
printf '%s\n%s\n%s\n' "$TMP" "$$" start >"$TMP/agents/holder"
expect_exit 2 STUB_HOLDER_PID=$$
says "held by running ($TMP) for pid $$"
released ""
ran_no_tests
[[ "$(sed -n 2p "$TMP/agents/holder")" == "$$" ]] || fail "the other run's claim was touched"
rm -f "$TMP/agents/holder"

rc=0
bash "$TMP/client/scripts/live-tests.sh" live:: >"$TMP/out" 2>&1 </dev/null || rc=$?
[[ "$rc" == 64 ]] || fail "no --budget exited $rc: $(cat "$TMP/out")"

echo "live_tests_test: ok"
