#!/usr/bin/env bash
# scripts/work-slot.sh [--label NAME] CMD...: runs CMD holding one of this Mac's $CCM_WORK_SLOTS (default 2) work slots,
# so that many checkouts build and test at once and the next one waits; nothing under a slot is timed (test-lock.sh is
# for that).
#
# Slot i is the lock $CCM_WORK_SLOTS_DIR/slot-<i> (default /tmp/ccm-work-slots), as scripts/lock-lib.sh describes. Under
# CCM_WORK_SLOT_HELD=<the holder's pid> (exported to CMD) a nested call runs in the slot it is already under.
set -u
# shellcheck source=lock-lib.sh
source "$(dirname "${BASH_SOURCE[0]}")/lock-lib.sh"
lock_sigdfl "$@"

NAME=work-slot
DIR="${CCM_WORK_SLOTS_DIR:-/tmp/ccm-work-slots}"
SLOTS="${CCM_WORK_SLOTS:-2}"
POLL_S="${CCM_WORK_SLOTS_POLL_S:-2}"
GRACE_S="${CCM_WORK_SLOTS_GRACE_S:-10}"
case "$SLOTS" in
0* | *[!0-9]*) echo "work-slot: CCM_WORK_SLOTS is '$SLOTS', not a positive whole number" >&2; exit 2 ;;
esac
lock_args "$@"

held="${CCM_WORK_SLOT_HELD:-}"
if [ -n "$held" ]; then
	for f in "$DIR"/slot-*/holder."$held"; do
		if nested_in "$held" "$f"; then exec "${CMD[@]}"; fi
	done
fi

acquire_any() {
	mkdir -p "$DIR" || exit 1
	for ((SLOT = 1; SLOT <= SLOTS; SLOT++)); do
		LOCK="$DIR/slot-$SLOT"
		if acquire; then return 0; fi
	done
	return 1
}

lock_identity
until acquire_any; do
	holders=""
	held_by=""
	for ((SLOT = 1; SLOT <= SLOTS; SLOT++)); do
		LOCK="$DIR/slot-$SLOT"
		f="$(holder_file)"
		[ -n "$f" ] || continue
		holders="$holders $f"
		held_by="${held_by:+$held_by; }$(holder_desc "$f")"
	done
	[ -z "$holders" ] || note "$holders" "waiting for one of this Mac's $SLOTS work slots, held by $held_by"
	sleep "$POLL_S"
done
export CCM_WORK_SLOT_HELD=$$
run_held
