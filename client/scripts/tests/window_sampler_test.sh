#!/usr/bin/env bash
# client/scripts/tests/window_sampler_test.sh: window-sampler.sh on a scratch copy of client/scripts. With a stub
# probe reporting chosen fields, each unsafe or unwatched report fails with its own message and a clean one passes
# the command's status through. With the real probe, a sampler ended by TERM leaves no probe or command running, a
# sampler killed outright leaves a probe that stops by itself, and a probe stalled across the stop fails the gap.
# The commands run copies of /bin/sleep from a scratch target directory; nothing opens a window.
set -Eeuo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/window-sampler-test.XXXXXX")"
TMP="$(cd "$TMP" && pwd -P)"
cleanup() {
  pkill -CONT -f "$TMP/" 2>/dev/null || true
  pkill -KILL -f "$TMP/" 2>/dev/null || true
  rm -rf "$TMP"
}
trap 'rc=$?; cleanup; exit $rc' EXIT
fail() { echo "window_sampler_test: $*" >&2; exit 1; }
trap 'echo "window_sampler_test: line $LINENO exited $?" >&2' ERR

[[ "$(uname -s)" == "Darwin" ]] || { echo "window_sampler_test: skipped (the probe is macOS-only)"; exit 0; }

export CARGO_TARGET_DIR="$TMP/target" WINDOW_SAMPLER_READY_DEADLINE_S=2
mkdir -p "$CARGO_TARGET_DIR"
cp /bin/sleep "$CARGO_TARGET_DIR/l3-fake"
FAKE="$CARGO_TARGET_DIR/l3-fake"

# A scratch client whose probe is either the real one (built from the copied source) or a stub.
make_client() {
  local dir="$TMP/$1"
  mkdir -p "$dir/client"
  rsync -a "$CLIENT/scripts/" "$dir/client/scripts/"
  echo "$dir/client"
}
REAL="$(make_client real)"
mkdir -p "$REAL/target/tools"
swiftc -O "$REAL/scripts/window-probe.swift" -o "$REAL/target/tools/window-probe"

STUB="$(make_client stub)"
mkdir -p "$STUB/target/tools"
# The stub writes "ready" unless STUB_NO_READY is set, then on TERM prints STUB_REPORT as the probe's report.
cat >"$STUB/target/tools/window-probe" <<'EOF'
#!/usr/bin/env bash
trap 'echo "$STUB_REPORT"; exit 0' TERM
[[ -n "${STUB_NO_READY:-}" ]] || echo ready >"$3"
while :; do sleep 0.05 & wait $!; done
EOF
chmod +x "$STUB/target/tools/window-probe"
touch "$STUB/target/tools/window-probe"

GOOD="samples=40 windows=0 launches=0 apps=0 front-changed=no procs-max=1 expected-max=1 samples-with-expected=3 max-gap-ms=20"

# Polls until no process matches PATTERN, for at most 5 s.
gone_within() {
  local pattern="$1" i
  for ((i = 0; i < 100; i++)); do
    pgrep -f "$pattern" >/dev/null || return 0
    sleep 0.05
  done
  return 1
}
# Polls until a process matches PATTERN, for at most 5 s.
up_within() {
  local pattern="$1" i
  for ((i = 0; i < 100; i++)); do
    pgrep -f "$pattern" >/dev/null && return 0
    sleep 0.05
  done
  return 1
}

# Runs the sampler with its output in a file, not a pipe: a probe it leaked would hold a pipe open and hang the test.
sampler() {
  local client="$1" rc=0
  shift
  "$client/scripts/window-sampler.sh" "$@" >"$TMP/out" 2>&1 || rc=$?
  out="$(cat "$TMP/out")"
  return "$rc"
}

# NAME WANT_RC REPORT WANT [SAMPLER ARGS...]: the stub reports REPORT; the sampler exits WANT_RC, saying WANT.
stub_case() {
  local name="$1" want_rc="$2" report="$3" want="$4" rc=0
  shift 4
  STUB_REPORT="$report" sampler "$STUB" "$@" || rc=$?
  [[ "$rc" == "$want_rc" ]] || fail "$name: exit $rc, not $want_rc:"$'\n'"$out"
  grep -Fq -- "$want" <<<"$out" || fail "$name: no \"$want\" in:"$'\n'"$out"
  echo "window_sampler_test: $name ok"
}
stub_case clean 3 "$GOOD" "max-gap-ms=20" --expect l3- sh -c 'exit 3'
stub_case window 1 "${GOOD/windows=0/windows=1}" "1 window samples from" --expect l3- true
stub_case launch 1 "${GOOD/apps=0/apps=2}" "LaunchServices saw apps" --expect l3- true
stub_case front 1 "${GOOD/front-changed=no/front-changed=yes}" "the frontmost app became one" --expect l3- true
stub_case gap 1 "${GOOD/max-gap-ms=20/max-gap-ms=340}" "two samples were 340 ms apart (> 100 ms)" --expect l3- true
stub_case unseen 1 "${GOOD/samples-with-expected=3/samples-with-expected=0}" "only 0 samples saw a l3- process" --expect l3- true
stub_case crowded 1 "${GOOD/expected-max=1/expected-max=5}" "5 l3- processes ran at once (> 2)" --expect l3- --at-most 2 true
stub_case silent 1 "" "the probe reported nothing" --expect l3- true
stub_case leftover 1 "$GOOD" "left running: " --expect l3- sh -c "\"$FAKE\" 30 >/dev/null 2>&1 &"
pkill -KILL -f "$FAKE" 2>/dev/null || true
STUB_NO_READY=1 STUB_REPORT="$GOOD" sampler "$STUB" --expect l3- touch "$TMP/ran" && fail "not-ready passed"
grep -Fq "the probe was not watching within 2 s; nothing was run" <<<"$out" || fail "not-ready: $out"
[[ ! -e "$TMP/ran" ]] || fail "not-ready: the command ran unwatched"
gone_within "$STUB/target/tools/window-probe " || fail "not-ready: the probe still runs"
echo "window_sampler_test: not-ready ok"

# Anchored, so a pattern never matches the sampler or a shell whose arguments merely mention the path.
PROBE="^$REAL/target/tools/window-probe "
COMMAND="^$FAKE 30$"
for signal in TERM KILL; do
  "$REAL/scripts/window-sampler.sh" --expect l3- "$FAKE" 30 >/dev/null 2>&1 &
  sampler=$!
  up_within "$COMMAND" || fail "SIG$signal: the command never started"
  kill "-$signal" "$sampler"
  wait "$sampler" 2>/dev/null || true
  gone_within "$PROBE" || fail "SIG$signal: window-probe still runs after the sampler got it: $(pgrep -lf "$PROBE")"
  if [[ "$signal" == TERM ]]; then
    gone_within "$COMMAND" || fail "SIGTERM: the command still runs unwatched after the sampler stopped"
  fi
  pkill -KILL -f "$COMMAND" 2>/dev/null || true
  echo "window_sampler_test: sampler-got-SIG$signal ok"
done

# The probe is stopped mid-run and resumed only after the sampler asked it to stop: the stall is the last gap.
sampler "$REAL" --expect l3- sh -c "
  \"$FAKE\" 0.2
  pkill -STOP -f '$PROBE'
  ( sleep 0.6; pkill -CONT -f '$PROBE' ) >/dev/null 2>&1 &
" && fail "tail-stall passed:"$'\n'"$out"
grep -Eq "two samples were [0-9]+ ms apart \(> 100 ms\)" <<<"$out" || fail "tail-stall: no gap failure in:"$'\n'"$out"
echo "window_sampler_test: tail-stall ok"
echo "window_sampler_test: ok"
