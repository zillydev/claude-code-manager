#!/usr/bin/env bash
# Nothing an agent runs by accident starts a build or the app: bare `make` and `make -p` only list the targets, and help
# lists every phony target. Runs against a scratch copy of the Makefile whose every script and tool is a stub that
# leaves a marker.
set -euo pipefail

REPO="$(cd "$(dirname "$0")/../.." && pwd)"
TMPS=()
unset CARGO_TARGET_DIR MAKEFLAGS MFLAGS MAKELEVEL

cleanup() {
  local d
  for d in "${TMPS[@]+"${TMPS[@]}"}"; do rm -rf "$d"; done
}

# T is the running subtest, so a failure inside a shared helper still names the test that broke.
fail() { printf 'FAIL %s: %s\n' "${T-?}" "$*" >&2; exit 1; }

scratch() {
  D="$(mktemp -d)"
  TMPS+=("$D")
  D="$(cd "$D" && pwd -P)"
  mkdir -p "$D/markers" "$D/bin"
}

# stub <path>: an executable that records its name in $D/markers and exits 0.
stub() {
  mkdir -p "$(dirname "$1")"
  printf '#!/bin/sh\necho "$0 $*" >>"%s/markers/%s"\n' "$D" "$(basename "$1")" >"$1"
  chmod +x "$1"
}

started() { ls -A "$D/markers"; }

# The real Makefile beside a stub for every script it names, with cargo, python3 and taskpolicy stubbed on PATH.
make_fixture() {
  scratch
  cp "$REPO/Makefile" "$D/Makefile"
  local p
  for p in $(grep -oE '(client/)?scripts/[A-Za-z0-9_./-]*' "$D/Makefile" | LC_ALL=C sort -u); do
    case "$p" in */) continue ;; esac
    stub "$D/$p"
  done
  for p in cargo python3 taskpolicy; do stub "$D/bin/$p"; done
  [[ -x "$D/client/scripts/bundle-app.sh" ]] || fail "the Makefile no longer names client/scripts/bundle-app.sh; update this test"
}

run_make() {
  RC=0
  OUT="$(cd "$D" && PATH="$D/bin:$PATH" make "$@" </dev/null 2>&1)" || RC=$?
}

bare_make_and_make_p_list_targets_and_start_nothing() {
  make_fixture
  local help line
  run_make -s help
  [[ "$RC" == 0 ]] || fail "make help exited $RC: $OUT"
  help="$OUT"
  [[ "$help" == *"usage: make <target>"* ]] || fail "make help printed no usage: $help"
  run_make -s
  [[ "$RC" == 0 ]] || fail "bare make exited $RC: $OUT"
  [[ "$OUT" == "$help" ]] || fail "bare make did not run help: $OUT"
  run_make -s -p
  [[ "$RC" == 0 ]] || fail "make -s -p exited $RC"
  # -p also dumps the help recipe's source, so match each printed (padded) line exactly, not a word of it.
  while IFS= read -r line; do
    grep -Fqx -- "$line" <<<"$OUT" || fail "make -s -p did not run help (no line '$line')"
  done <<<"$help"
  [[ -z "$(started)" ]] || fail "started: $(started)"
  echo "ok bare_make_and_make_p_list_targets_and_start_nothing"
}

every_phony_target_is_in_help() {
  make_fixture
  local t
  run_make -s help
  for t in $(sed -n 's/^\.PHONY://p' "$D/Makefile"); do
    grep -Eq "^  $t +[^ ]" <<<"$OUT" || fail "make help does not list '$t'; add it to the help target"
  done
  [[ -z "$(started)" ]] || fail "started: $(started)"
  echo "ok every_phony_target_is_in_help"
}

the_stubs_catch_a_target_that_runs() {
  make_fixture
  run_make -s build-client-app
  [[ "$RC" == 0 && -s "$D/markers/bundle-app.sh" ]] ||
    fail "make build-client-app left no marker, so the 'started nothing' checks above prove nothing: $OUT $(started)"
  echo "ok the_stubs_catch_a_target_that_runs"
}

for t in bare_make_and_make_p_list_targets_and_start_nothing every_phony_target_is_in_help \
  the_stubs_catch_a_target_that_runs; do
  (T="$t"; trap 'rc=$?; cleanup; exit $rc' EXIT; "$t")
done
echo "all ok"
