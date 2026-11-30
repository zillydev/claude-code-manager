#!/usr/bin/env bash
# Nothing an agent runs opens the dev window: bare `make` and `make -p` only list the targets, and scripts/dev.sh
# refuses an agent session or a stdin that is not a terminal. Runs against scratch copies whose every launcher is a
# stub that leaves a marker, so no window, Vite or build ever starts.
set -euo pipefail

REPO="$(cd "$(dirname "$0")/../.." && pwd)"
TMPS=()
unset CLAUDE_CODE_SESSION_ID CLAUDE_CODE_CHILD_SESSION CARGO_TARGET_DIR GUIDED PORT MAKEFLAGS MFLAGS MAKELEVEL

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

# The real Makefile beside a stub for every script it names, with npm, npx, cargo and node stubbed on PATH.
make_fixture() {
  scratch
  cp "$REPO/Makefile" "$D/Makefile"
  local p
  for p in $(grep -o 'scripts/[A-Za-z0-9_./-]*' "$D/Makefile" | LC_ALL=C sort -u); do
    case "$p" in */) continue ;; esac
    stub "$D/$p"
  done
  for p in npm npx cargo node; do stub "$D/bin/$p"; done
  [[ -x "$D/scripts/dev.sh" ]] || fail "the Makefile no longer names scripts/dev.sh; update this test"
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

# The real scripts/dev.sh in a repo layout whose Vite, app binary, guided.sh, npm, cargo, curl and node are stubs.
dev_fixture() {
  scratch
  mkdir -p "$D/scripts"
  cp "$REPO/scripts/dev.sh" "$D/scripts/dev.sh"
  stub "$D/scripts/guided.sh"
  stub "$D/target/debug/claude-code-manager-app"
  local p
  for p in npm cargo curl node; do stub "$D/bin/$p"; done
  # dev.sh waits on Vite's pid, so the stub stays up until dev.sh's cleanup kills it.
  stub "$D/crates/app/frontend/node_modules/.bin/vite"
  echo 'exec sleep 30' >>"$D/crates/app/frontend/node_modules/.bin/vite"
}

# dev_without_tty [VAR=value ...]: scripts/dev.sh with stdin from /dev/null.
dev_without_tty() {
  RC=0
  OUT="$(cd "$D" && env PATH="$D/bin:$PATH" "$@" "$BASH" scripts/dev.sh </dev/null 2>&1)" || RC=$?
}

# dev_on_tty [VAR=value ...]: scripts/dev.sh with a pty as stdin (macOS script(1)).
dev_on_tty() {
  RC=0
  OUT="$(cd "$D" && env PATH="$D/bin:$PATH" "$@" script -q /dev/null "$BASH" scripts/dev.sh </dev/null 2>&1)" || RC=$?
}

# expect_refusal <reason>: dev.sh exited non-zero, named <reason> and scripts/agent-app.sh, and started nothing.
expect_refusal() {
  [[ "$RC" != 0 ]] || fail "dev.sh exited 0, want a refusal ($1): $OUT"
  [[ "$OUT" == *"refusing to start ($1)"* ]] || fail "no refusal naming '$1': $OUT"
  [[ "$OUT" == *"scripts/agent-app.sh start"* ]] || fail "the refusal does not point at scripts/agent-app.sh: $OUT"
  [[ -z "$(started)" ]] || fail "started: $(started)"
}

the_stubs_catch_a_launch_from_a_tty() {
  dev_fixture
  dev_on_tty
  [[ "$RC" == 0 ]] || fail "dev.sh on a tty with no agent session exited $RC: $OUT"
  [[ -s "$D/markers/vite" && -s "$D/markers/cargo" && -s "$D/markers/claude-code-manager-app" ]] ||
    fail "a real launch left no markers, so the refusals below prove nothing: $(started)"
  echo "ok the_stubs_catch_a_launch_from_a_tty"
}

dev_refuses_a_stdin_that_is_not_a_terminal() {
  dev_fixture
  dev_without_tty
  expect_refusal "stdin is not a terminal"
  dev_without_tty GUIDED=1
  expect_refusal "stdin is not a terminal"
  echo "ok dev_refuses_a_stdin_that_is_not_a_terminal"
}

dev_refuses_an_agent_session_even_on_a_tty() {
  dev_fixture
  dev_on_tty CLAUDE_CODE_SESSION_ID=abc
  expect_refusal "CLAUDE_CODE_SESSION_ID is set"
  dev_on_tty CLAUDE_CODE_CHILD_SESSION=1
  expect_refusal "CLAUDE_CODE_CHILD_SESSION is set"
  dev_on_tty CLAUDE_CODE_SESSION_ID=
  expect_refusal "CLAUDE_CODE_SESSION_ID is set"
  dev_on_tty GUIDED=1 CLAUDE_CODE_CHILD_SESSION=1
  expect_refusal "CLAUDE_CODE_CHILD_SESSION is set"
  echo "ok dev_refuses_an_agent_session_even_on_a_tty"
}

make_dev_refuses_without_a_tty() {
  make_fixture
  cp "$REPO/scripts/dev.sh" "$D/scripts/dev.sh"
  run_make -s dev
  expect_refusal "stdin is not a terminal"
  run_make -s dev-guided
  expect_refusal "stdin is not a terminal"
  echo "ok make_dev_refuses_without_a_tty"
}

for t in bare_make_and_make_p_list_targets_and_start_nothing every_phony_target_is_in_help \
  the_stubs_catch_a_launch_from_a_tty dev_refuses_a_stdin_that_is_not_a_terminal \
  dev_refuses_an_agent_session_even_on_a_tty make_dev_refuses_without_a_tty; do
  (T="$t"; trap 'rc=$?; cleanup; exit $rc' EXIT; "$t")
done
echo "all ok"
