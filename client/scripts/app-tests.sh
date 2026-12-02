#!/usr/bin/env bash
# client/scripts/app-tests.sh [TEST NAME FILTER...] [-- TEST HARNESS ARGS...]: the only way to run
# ccm-app's binary tests. It refuses a build-flag override and any cargo option, runs the
# structure gates (Rune's headless tooling and the pinned profiles), then runs the bin's tooling test
# and the binary tests under one window-sampler run. Both cargo commands build alike, so a build that
# would open windows fails before any process is spawned, and a run that opens one anyway fails loudly.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"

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

"$CLIENT/scripts/check-structure.sh"
cd "$CLIENT"
# The filters go to the test harness, which takes several (cargo's own TESTNAME takes one).
args=()
if [[ "${#filters[@]}" -gt 0 || "${#harness[@]}" -gt 0 ]]; then args=(-- ${filters[@]+"${filters[@]}"} ${harness[@]+"${harness[@]}"}); fi
# The tooling test vouches for the binary tests only if it ran, so it is named exactly and must be the one that passed.
read -r -d '' run <<'RUN' || true
out="$(cargo test -p ccm-app --bin ccm-app --locked -- --exact tests::rune_tooling_is_compiled_in)" || { printf '%s\n' "$out"; exit 1; }
printf '%s\n' "$out"
if [[ "$out" != *"test result: ok. 1 passed;"* ]]; then
  echo "app-tests: tests::rune_tooling_is_compiled_in did not run; restore it in ccm-app/src/main.rs before any binary test spawns ccm-app" >&2
  exit 1
fi
exec cargo test -p ccm-app --locked "$@"
RUN
# ccm-app's binary tests run at most twice the cores at once (support::spawn's slots, from available_parallelism).
at_most=$((2 * $(getconf _NPROCESSORS_ONLN)))
exec "$CLIENT/scripts/window-sampler.sh" --expect ccm-app --at-most "$at_most" bash -c "$run" app-tests ${args[@]+"${args[@]}"}
