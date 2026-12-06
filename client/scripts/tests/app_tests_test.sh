#!/usr/bin/env bash
# client/scripts/tests/app_tests_test.sh: app-tests.sh refuses, before any gate or build, a cargo target dir outside this
# checkout's client/target, however it is set: CARGO_TARGET_DIR, CARGO_BUILD_TARGET_DIR or build.target-dir in a cargo
# config. A shared target dir would let another checkout's build replace target/debug/ccm-app mid-run.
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
echo "app_tests_test: ok"
