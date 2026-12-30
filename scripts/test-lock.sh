#!/usr/bin/env bash
# scripts/test-lock.sh [--label NAME] CMD...: runs CMD holding this Mac's one heavy-test lock, so two checkouts'
# timed suites never share the cores and push each other's gates over budget; a second caller waits its turn.
#
# The lock is $CCM_HEAVY_LOCK (default /tmp/ccm-heavy-test.lock), as scripts/lock-lib.sh describes. Under
# CCM_HEAVY_LOCK_HELD=<the holder's pid> (exported to CMD) a nested call from a live holder, or from inside its group,
# runs straight through.
set -u
# shellcheck source=lock-lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lock-lib.sh"
lock_sigdfl "$@"

NAME=test-lock
LOCK="${CCM_HEAVY_LOCK:-/tmp/ccm-heavy-test.lock}"
# The poll interval is the requirement here: a waiter checks the holder this often.
POLL_S="${CCM_HEAVY_LOCK_POLL_S:-2}"
# A lock dir with no readable holder file this long (a holder killed between mkdir and its write) is stale.
GRACE_S="${CCM_HEAVY_LOCK_GRACE_S:-10}"
lock_args "$@"

held="${CCM_HEAVY_LOCK_HELD:-}"
if nested_in "$held" "$LOCK/holder.$held"; then exec "${CMD[@]}"; fi

lock_identity
until acquire; do
	f="$(holder_file)"
	[ -z "$f" ] || note "$f" "waiting for the heavy-test lock held by $(holder_desc "$f")"
	sleep "$POLL_S"
done
export CCM_HEAVY_LOCK_HELD=$$
run_held
