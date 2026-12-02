#!/usr/bin/env bash
# client/scripts/window-sampler.sh --expect PREFIX [--at-most N] COMMAND...: runs COMMAND while window-probe
# watches every window, LaunchServices app and frontmost app of an executable under the cargo target directory,
# and fails when any shows up, so a test run that would open a window on the user's Mac is caught, not just
# seen. With --at-most it also fails when more than N PREFIX processes were seen running at once.
# It exports CCM_WINDOW_SAMPLED=1, which ccm-app's binary tests require before they spawn.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# No two samples (nor the last and the stop) over MAX_GAP_MS apart, so any window up that long is seen.
MAX_GAP_MS=100
# Samples that saw a PREFIX process, proving the probe's directory and prefix match what ran.
MIN_EXPECTED=1
# How long the probe may take to start watching (compiled, it takes well under a second); tests shorten it.
READY_DEADLINE_S="${WINDOW_SAMPLER_READY_DEADLINE_S:-10}"

usage() {
  echo "usage: window-sampler.sh --expect PREFIX [--at-most N] COMMAND..." >&2
  exit 2
}
[[ "${1:-}" == "--expect" && -n "${2:-}" ]] || usage
expect="$2"
shift 2
at_most=""
if [[ "${1:-}" == "--at-most" ]]; then
  [[ "${2:-}" =~ ^[1-9][0-9]*$ ]] || usage
  at_most="$2"
  shift 2
fi
[[ -n "${1:-}" ]] || usage

if [[ "$(uname -s)" != "Darwin" ]]; then
  CCM_WINDOW_SAMPLED=1 exec "$@"
fi

target="${CARGO_TARGET_DIR:-$CLIENT/target}"
mkdir -p "$target"
target="$(cd "$target" && pwd -P)"

probe="$CLIENT/target/tools/window-probe"
source="$CLIENT/scripts/window-probe.swift"
if [[ ! -x "$probe" || "$source" -nt "$probe" ]]; then
  mkdir -p "$(dirname "$probe")"
  swiftc -O "$source" -o "$probe"
fi

# Processes of the expected name still alive from the target directory, one "pid path" per line.
leftovers() {
  ps -axo pid=,comm= | awk -v root="$target/" -v expect="$expect" '{
    path = $0; sub(/^ *[0-9]+ +/, "", path)
    n = split(path, parts, "/")
    if (index(path, root) == 1 && index(parts[n], expect) == 1) print $1, path
  }'
}

before="$(leftovers)"
if [[ -n "$before" ]]; then
  echo "window-sampler: refusing to start while these run from $target (stop them first):" >&2
  echo "$before" >&2
  exit 1
fi

# Stops each pid and everything under it, children first, so nothing outlives the watch.
stop_tree() {
  local pid
  for pid in "$@"; do
    [[ -n "$pid" ]] || continue
    stop_tree $(pgrep -P "$pid" 2>/dev/null || true)
    kill -TERM "$pid" 2>/dev/null || true
  done
}

work="$(mktemp -d "${TMPDIR:-/tmp}/window-sampler.XXXXXX")"
command_pid="" lsappinfo_pid="" probe_pid=""
# Whatever ends the sampler (a timeout, make, an agent's TERM) ends the command, the witnesses and the probe with
# it: a command left running is unwatched, and a probe left running spins a core.
trap 'rc=$?; stop_tree "$command_pid" "$lsappinfo_pid" "$probe_pid"; rm -rf "$work"; exit "$rc"' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
front_before="$(lsappinfo front 2>/dev/null || true)"

mkfifo "$work/ready"
"$probe" "$target" "$expect" "$work/ready" >"$work/probe.out" &
probe_pid=$!
# The command starts only once the probe watches (launch observer installed, first sample taken), so the whole
# run, however brief, falls inside the watch. Opened read-write, the FIFO never blocks the open itself.
if ! read -r -t "$READY_DEADLINE_S" ready <>"$work/ready" || [[ "$ready" != "ready" ]]; then
  echo "window-sampler: the probe was not watching within ${READY_DEADLINE_S} s; nothing was run" >&2
  exit 1
fi

# lsappinfo answers from LaunchServices' own table, a second witness beside the probe's NSWorkspace view. It
# stops with the sampler even when a SIGKILL skips the EXIT trap.
(
  entries=0
  while [[ ! -e "$work/stop" ]] && kill -0 "$$" 2>/dev/null; do
    found="$(lsappinfo list 2>/dev/null | grep -c "executable path=\"$target/" || true)"
    entries=$((entries + found))
    echo "$entries" >"$work/lsappinfo"
  done
) &
lsappinfo_pid=$!

# In the background, so a signal to the sampler runs its trap now rather than after the command; stdin is passed
# on explicitly, as a background command would otherwise read /dev/null.
CCM_WINDOW_SAMPLED=1 "$@" <&0 &
command_pid=$!
set +e
wait "$command_pid"
status=$?
set -e
command_pid=""

touch "$work/stop"
wait "$lsappinfo_pid" 2>/dev/null || true
lsappinfo_pid=""
kill -TERM "$probe_pid" 2>/dev/null || true
wait "$probe_pid" 2>/dev/null || true
probe_pid=""

report="$(cat "$work/probe.out")"
field() { tr ' ' '\n' <<<"$report" | sed -n "s/^$1=//p"; }
samples="$(field samples)"
windows="$(field windows)"
launches="$(field launches)"
apps="$(field apps)"
front="$(field front-changed)"
procs="$(field procs-max)"
concurrent="$(field expected-max)"
expected="$(field samples-with-expected)"
max_gap="$(field max-gap-ms)"
listed="$(cat "$work/lsappinfo" 2>/dev/null || echo 0)"
if [[ -z "$samples" || -z "$max_gap" ]]; then
  echo "window-sampler: the probe reported nothing ($report)" >&2
  exit 1
fi
launchservices=$((launches + apps + listed))
echo "window-sampler: samples=$samples windows=$windows launchservices=$launchservices front-changed=$front procs-max=$procs expected-max=$concurrent samples-with-expected=$expected max-gap-ms=$max_gap"

after="$(leftovers)"
unsafe=()
[[ "$windows" -gt 0 ]] && unsafe+=("$windows window samples from $target")
[[ "$launchservices" -gt 0 ]] && unsafe+=("LaunchServices saw apps from $target (launches=$launches apps=$apps lsappinfo=$listed)")
[[ "$front" != "no" ]] && unsafe+=("the frontmost app became one from $target (was: ${front_before:-unknown})")
[[ -n "$after" ]] && unsafe+=("left running: $(tr '\n' ' ' <<<"$after")")
unwatched=()
[[ "$max_gap" -gt "$MAX_GAP_MS" ]] &&
  unwatched+=("two samples were $max_gap ms apart (> $MAX_GAP_MS ms): the run was not watched closely enough; run it again on a less loaded Mac")
[[ "$expected" -lt "$MIN_EXPECTED" ]] &&
  unwatched+=("only $expected samples saw a $expect process (< $MIN_EXPECTED): check --expect against the executables under $target; a $expect process that lives less than one gap ($max_gap ms) can fall between samples on a loaded Mac, so then run it again")
[[ -n "$at_most" && "$concurrent" -gt "$at_most" ]] &&
  unwatched+=("$concurrent $expect processes ran at once (> $at_most): start every one through the one capped spawn path (ccm-app's support::spawn)")
if [[ "${#unsafe[@]}" -gt 0 ]]; then
  printf 'window-sampler: ✗ %s\n' "${unsafe[@]}" >&2
  echo "window-sampler: stop now: pkill -x ccm-app, then find what opened a window (a Rune build without its headless tooling, or a run without --snap/--tree/--script)" >&2
  exit 1
fi
if [[ "${#unwatched[@]}" -gt 0 ]]; then
  printf 'window-sampler: ✗ %s\n' "${unwatched[@]}" >&2
  exit 1
fi
exit "$status"
