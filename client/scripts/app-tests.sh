#!/usr/bin/env bash
# client/scripts/app-tests.sh [TEST NAME FILTER...] [-- TEST HARNESS ARGS...]: the only way to run
# ccm-app's binary tests. It refuses a build-flag override and any cargo option, runs the
# structure gates (Rune's headless tooling and the pinned profiles), then runs the bin's tooling test
# and, only once it passed, the binary tests under CCM_REQUIRE_HEADLESS=1. Both cargo commands build alike, so a build
# that would open windows fails before any process is spawned.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=../../scripts/cool.sh
source "$CLIENT/../scripts/cool.sh"

for name in RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS $(compgen -e | grep -E '^CARGO_PROFILE_|^CARGO_TARGET_.*_RUSTFLAGS$' || true); do
  if [[ -n "${!name+set}" ]]; then
    echo "app-tests: $name is set; build flags and profiles are fixed for headless safety, so unset it and run again" >&2
    exit 1
  fi
done

# Before `--` only test-name filters: a cargo option (--release, --profile, --config, --features, …)
# would build the binary tests unlike the tooling test that vouches for them.
filters=()
harness=()
while [[ "$#" -gt 0 ]]; do
  if [[ "$1" == "--" ]]; then
    shift
    harness=("$@")
    break
  fi
  if [[ "$1" == -* || "$1" == +* ]]; then
    echo "app-tests: $1 is a cargo option; only test-name filters, and test-harness arguments after --, are taken" >&2
    exit 1
  fi
  filters+=("$1")
  shift
done

# The harness runs target/debug/ccm-app by path, so a target dir another checkout also builds into could swap the binary
# between the tooling test that vouched for it and the runs.
own="$CLIENT/target"
target="$(cd "$CLIENT" && cargo metadata --format-version 1 --no-deps --locked | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')"
if [[ "$target" != "$own" ]]; then
  echo "app-tests: cargo builds into $target, not this checkout's $own; another checkout's build could replace ccm-app mid-run, so unset CARGO_TARGET_DIR, CARGO_BUILD_TARGET_DIR or build.target-dir and run again" >&2
  exit 1
fi

"$CLIENT/scripts/check-structure.sh"
"$CLIENT/../scripts/own-target.sh" "$CLIENT"
"$CLIENT/../scripts/own-target.sh" "$CLIENT/.."
cd "$CLIENT"
# The filters go to the test harness, which takes several (cargo's own TESTNAME takes one).
args=()
if [[ "${#filters[@]}" -gt 0 || "${#harness[@]}" -gt 0 ]]; then args=(-- ${filters[@]+"${filters[@]}"} ${harness[@]+"${harness[@]}"}); fi
# The tooling test vouches for the binary tests only if it ran; skip work-slot queueing for this 1 ms compile-time check.
out="$(CCM_NO_WORK_SLOT=1 cargo test -p ccm-app --bin ccm-app --locked -- --exact tests::rune_tooling_is_compiled_in)" || { printf '%s\n' "$out"; exit 1; }
printf '%s\n' "$out"
if [[ "$out" != *"test result: ok. 1 passed;"* ]]; then
  echo "app-tests: tests::rune_tooling_is_compiled_in did not run; restore it in ccm-app/src/main.rs before any binary test spawns ccm-app" >&2
  exit 1
fi
# support::spawn refuses to start ccm-app without CCM_APP_TESTS, so a bare `cargo test -p ccm-app` fails instead of
# skipping these checks; support::bare hands every run CCM_REQUIRE_HEADLESS, on which ccm-app refuses to start unless
# Rune sees the run as headless, so a malformed test flag never opens a window.
# A caller that just built this checkout's own ccm (make test-client) hands it down; any other path could be a stale or
# foreign helper, so it is built here, from the repo root so rustup picks the root toolchain.
root="$(cd "$CLIENT/.." && pwd -P)"
helper="${CCM_TEST_HELPER:-}"
resolved="$(cd "$(dirname "${helper:-/}")" 2>/dev/null && pwd -P || true)/$(basename "$helper")"
if [[ "$resolved" != "$root/target/debug/ccm" || ! -f "$resolved" || -L "$resolved" || ! -x "$resolved" ]]; then
  resolved="$(cd "$root" && cargo build --manifest-path "$root/Cargo.toml" -p claude-code-manager-cli --bin ccm --locked --message-format=json-render-diagnostics | python3 -I -c 'import json, sys
for line in sys.stdin:
    m=json.loads(line)
    if m.get("reason")=="compiler-artifact" and m["target"]["name"]=="ccm" and m.get("executable"):
        print(m["executable"])
')"
fi
[[ -x "$resolved" ]] || { echo "app-tests: cargo did not report the ccm helper" >&2; exit 1; }
CCM_TEST_HELPER="$resolved" CCM_APP_TESTS=1 CCM_REQUIRE_HEADLESS=1 exec cargo test -p ccm-app --locked ${args[@]+"${args[@]}"}
