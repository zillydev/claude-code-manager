#!/usr/bin/env bash
# client/scripts/tests/live_queue_test.sh: live-queue.sh on canned logs: queueing for a GPU slot comes off the target that
# queued, through every walk that followed, and never off time a walk was running.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
source "$CLIENT/scripts/live-queue.sh"
LOG="$(mktemp "${TMPDIR:-/tmp}/live-queue-test.XXXXXX")"
trap 'rm -f "$LOG"' EXIT
fail() { echo "live_queue_test: $*" >&2; exit 1; }

# walk NAME ASKS HOLDS FREES [AFTER]: a walk's lines, in seconds from 1798700000; `.` for one not printed yet. The first
# comes behind other output, as libtest's own line does.
walk() {
  echo "test live::walks ... ccm-gpu-slot: $1 asks $((1798700000 + $2)).125 ${5:--}"
  if [[ "$3" != . ]]; then echo "ccm-gpu-slot: $1 holds $((1798700000 + $3)).125"; fi
  if [[ "$4" != . ]]; then echo "ccm-gpu-slot: $1 frees $((1798700000 + $4)).125"; fi
}
target() { echo "     Running tests/$1/main.rs (target/debug/deps/$1-51f344a0d812ffb7)"; }
finished() { echo "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in $1s"; }

# ran WHAT WANT: what `slowest` says of the log on stdin.
ran() {
  local got
  cat >"$LOG"
  got="$(slowest "$LOG")"
  [[ "$got" == "$2" ]] || fail "$1: \"$got\", not \"$2\""
}
# under_way WHAT NOW WANT: what `queued_by` says of the log on stdin NOW seconds in.
under_way() {
  local got
  cat >"$LOG"
  got="$(queued_by "$((1798700000 + $2)).125" "$LOG")"
  [[ "$got" == "$3" ]] || fail "$1: \"$got\", not \"$3\""
}

{ target live; finished 44.99; } | ran "no walk" "44.99 0.00 44.99"
{ target live; walk a 1 1 40; finished 41.50; } | ran "a free slot" "41.50 0.00 41.50"
{ target live; walk a 1 21 50; finished 51.50; } | ran "one walk that queued" "31.50 20.00 51.50"
{ target live; walk a 0 0 30; walk b 0 30 60; finished 61.00; } | ran "a walk that queued beside one that ran" "31.00 30.00 61.00"
{ target live; walk a 0 0 50; walk b 0 45 55; finished 56.00; } | ran "a slow walk beside one that queued" "51.00 5.00 56.00"
{ target live; walk a 0 20 40; walk b 41 41 49 a; finished 50.00; } | ran "a walk after one that queued" "30.00 20.00 50.00"
{ target live; walk a 0 20 40; walk b 41 51 59 a; finished 60.00; } | ran "both queued" "30.00 30.00 60.00"
{ target live; walk a 0 20 40; walk b 0 0 38; walk c 41 41 49 a,b; finished 50.00; } | ran "a walk after two" "48.00 2.00 50.00"
{ target live; walk a 0 20 40; walk b 41 41 49; finished 50.00; } | ran "an order nobody named" "50.00 0.00 50.00"
{ target offline; walk a 0 30 60; finished 60.00; target live; walk a 60 60 100; finished 40.00; } \
  | ran "each target on its own" "40.00 0.00 40.00"
echo "error: could not compile" | ran "no target" ""

{ target live; walk a 0 . .; } | under_way "a walk still in the queue" 90 "90.00"
{ target live; walk a 0 60 .; } | under_way "one that got its slot" 90 "60.00"
{ target live; walk a 0 0 .; walk b 0 . .; } | under_way "one in the queue beside one that hangs" 90 "0.00"
{ target live; walk a 0 0 30; walk b 31 . . a; } | under_way "a later walk in the queue" 90 "59.00"
{ target live; } | under_way "none started" 90 "0.00"

echo "live_queue_test: ok"
