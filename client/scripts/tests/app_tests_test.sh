#!/usr/bin/env bash
# client/scripts/tests/app_tests_test.sh: app-tests.sh refuses, before any gate or build, a cargo target dir outside this
# checkout's client/target, however it is set: CARGO_TARGET_DIR, CARGO_BUILD_TARGET_DIR or build.target-dir in a cargo
# config. A shared target dir would let another checkout's build replace target/debug/ccm-app mid-run. On a scratch copy
# with cargo stubbed: a CCM_TEST_HELPER is reused only when it is this checkout's own built ccm, and the run restarts
# itself at utility QoS once, but not under make perf or CCM_NO_COOL.
set -Eeuo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/app-tests-test.XXXXXX")"
TMP="$(cd "$TMP" && pwd -P)"
trap 'rc=$?; rm -rf "$TMP"; exit $rc' EXIT
fail() { echo "app_tests_test: $*" >&2; exit 1; }
trap 'echo "app_tests_test: line $LINENO exited $?" >&2' ERR

mkdir -p "$TMP/cargo-home"
printf '[build]\ntarget-dir = "%s/shared"\n' "$TMP" >"$TMP/cargo-home/config.toml"
# Each case: NAME and the env that points cargo at $TMP/shared.
cases=(
  "env CARGO_TARGET_DIR=$TMP/shared"
  "build-env CARGO_BUILD_TARGET_DIR=$TMP/shared"
  "config CARGO_HOME=$TMP/cargo-home"
)
for case in "${cases[@]}"; do
  read -r name setting <<<"$case"
  rc=0
  out="$(env "$setting" "$CLIENT/scripts/app-tests.sh" 2>&1 </dev/null)" || rc=$?
  [[ "$rc" == 1 ]] || fail "$name: exited $rc, not 1: $out"
  [[ "$out" == *"cargo builds into $TMP/shared, not this checkout's $CLIENT/target"* ]] || fail "$name: no refusal naming both dirs: $out"
  [[ "$out" != *"check-structure: ok"* ]] || fail "$name: the gates ran before the refusal: $out"
  [[ ! -e "$TMP/shared" ]] || fail "$name: something built into the shared target dir"
  echo "app_tests_test: $name refused"
done

FX="$TMP/fx"
mkdir -p "$FX/client/scripts" "$FX/scripts" "$FX/bin" "$FX/target/debug" "$TMP/elsewhere"
cp "$CLIENT/scripts/app-tests.sh" "$FX/client/scripts/"
cp "$CLIENT/../scripts/cool.sh" "$FX/scripts/"
printf '#!/bin/sh\n' | tee "$FX/client/scripts/check-structure.sh" >"$FX/scripts/own-target.sh"
# cargo: logs each call with the helper it was handed; a build writes and reports this checkout's ccm.
cat >"$FX/bin/cargo" <<STUB
#!/bin/sh
echo "\$1 helper=\${CCM_TEST_HELPER:-}" >>"$FX/log"
case "\$1" in
metadata) echo '{"target_directory": "$FX/client/target"}' ;;
build)
  printf '#!/bin/sh\n' >"$FX/target/debug/ccm" && chmod +x "$FX/target/debug/ccm"
  echo '{"reason": "compiler-artifact", "target": {"name": "ccm"}, "executable": "$FX/target/debug/ccm"}' ;;
test) echo "test result: ok. 1 passed;" ;;
esac
STUB
printf '#!/bin/sh\necho "taskpolicy $1 $2" >>"%s/log"\nshift 2\nexec "$@"\n' "$FX" >"$FX/bin/taskpolicy"
chmod +x "$FX/bin/"* "$FX/scripts/own-target.sh" "$FX/client/scripts/"*.sh
own="$FX/target/debug/ccm"

# run_fx [VAR=VALUE...]: app-tests.sh in the scratch copy; its log lands in $log.
run_fx() {
  : >"$FX/log"
  out="$(env -u CCM_TEST_HELPER -u CCM_COOLED -u CCM_NO_COOL -u CCM_HEAVY_LOCK_HELD PATH="$FX/bin:$PATH" "$@" \
    "$FX/client/scripts/app-tests.sh" 2>&1 </dev/null)" || fail "$*: the scratch run failed: $out"
  log="$(cat "$FX/log")"
  [[ "$(tail -1 "$FX/log")" == "test helper=$own" ]] || fail "$*: the binary tests did not get $own: $log"
}
built() { [[ "$log" == *$'\nbuild '* ]]; }

run_fx
built || fail "no CCM_TEST_HELPER: ccm was not built: $log"
run_fx CCM_TEST_HELPER="$own"
if built; then fail "this checkout's own ccm was built again: $log"; fi
run_fx CCM_TEST_HELPER="$FX/client/../target/debug/ccm"
if built; then fail "this checkout's own ccm by another path was built again: $log"; fi
echo "app_tests_test: an own helper is reused"

cp "$own" "$TMP/elsewhere/ccm"
ln -s "$TMP/elsewhere/ccm" "$FX/target/debug/link"
for helper in "$TMP/elsewhere/ccm" "$FX/target/debug/link" "$FX/target/debug" "$FX/none/ccm" ccm; do
  run_fx CCM_TEST_HELPER="$helper"
  built || fail "CCM_TEST_HELPER=$helper was taken for this checkout's own: $log"
done
ln -sf "$TMP/elsewhere/ccm" "$own"
run_fx CCM_TEST_HELPER="$own"
built || fail "a ccm that links out of this checkout was reused: $log"
rm "$own" "$TMP/elsewhere/ccm"
run_fx CCM_TEST_HELPER="$own"
built || fail "a missing ccm was not built: $log"
chmod -x "$own"
run_fx CCM_TEST_HELPER="$own"
built || fail "a ccm that is not executable was not built: $log"
echo "app_tests_test: any other helper is built instead"

run_fx
[[ "$(grep -c '^taskpolicy -c utility$' "$FX/log")" == 1 ]] || fail "a direct run did not restart once at utility QoS: $log"
for setting in CCM_NO_COOL=1 CCM_HEAVY_LOCK_HELD=1 CCM_COOLED=1; do
  run_fx "$setting"
  [[ "$log" != *taskpolicy* ]] || fail "$setting: the run changed its QoS: $log"
done
echo "app_tests_test: utility QoS but under make perf and CCM_NO_COOL"
echo "app_tests_test: ok"
