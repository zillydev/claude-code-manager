#!/usr/bin/env bash
# work-slot.sh on throwaway slots, and the Makefile's use of it; test_lock_test.sh covers the rest of lock-lib.sh. A run
# under another bash runs again under /bin/bash, macOS's 3.2.
set -euo pipefail

if [ -z "${WORK_SLOT_TEST_INNER:-}" ] && [ -x /bin/bash ] &&
	[ "$(/bin/bash -c 'echo "$BASH_VERSION"')" != "$BASH_VERSION" ]; then
	WORK_SLOT_TEST_INNER=1 /bin/bash "$0" "$@" >/dev/null || { echo "work_slot_test: failed under /bin/bash (above)" >&2; exit 1; }
	WORK_SLOT_TEST_INNER=1 exec "$BASH" "$0" "$@"
fi

REPO="$(cd "$(dirname "$0")/../.." && pwd -P)"
SLOT_SH="$REPO/scripts/work-slot.sh"
TMP="$(mktemp -d)"
trap 'rc=$?; jobs -p | xargs kill 2>/dev/null || true; rm -rf "$TMP"; exit $rc' EXIT
fail() { echo "work_slot_test: $*" >&2; exit 1; }

unset CCM_WORK_SLOT_HELD CCM_WORK_SLOTS
export CCM_WORK_SLOTS_POLL_S=0.05 CCM_WORK_SLOTS_GRACE_S=1

until_true() {
	local what="$1"
	shift
	for _ in $(seq 500); do
		"$@" && return 0
		sleep 0.02
	done
	fail "timed out waiting for $what"
}
gone() { ! kill -0 "$1" 2>/dev/null; }
spawn() { "$BASH" "$SLOT_SH" "$@" & }
slot_count() { find "$CCM_WORK_SLOTS_DIR" -mindepth 1 -maxdepth 1 2>/dev/null | wc -l | tr -d ' '; }
no_slots() { [ "$(slot_count)" = 0 ]; }
# A command that notes its start as NAME.in, then runs until NAME.go exists.
held_open() { echo "touch '$TMP/$1.in'; until [ -e '$TMP/$1.go' ]; do sleep 0.02; done"; }

# run_concurrency N: N commands hold N slots at once, the next waits and starts once one of them ends.
run_concurrency() {
	local n="$1" i pids=() last
	for ((i = 1; i <= n; i++)); do
		spawn --label "job $i" sh -c "$(held_open "$i")"
		pids+=("$!")
	done
	for ((i = 1; i <= n; i++)); do until_true "command $i of $n to run beside the others" test -e "$TMP/$i.in"; done
	[ "$(slot_count)" = "$n" ] || fail "$n commands hold $(slot_count) slots"
	spawn --label last sh -c "$(held_open last)" 2>"$TMP/last.err"
	last=$!
	until_true "the waiting message" grep -q "waiting for one of this Mac's $n work slots" "$TMP/last.err"
	for ((i = 1; i <= n; i++)); do
		grep -q "pid ${pids[i - 1]} (checkout $(pwd -P), job $i) since " "$TMP/last.err" || fail "holder $i is unnamed: $(cat "$TMP/last.err")"
	done
	sleep 0.3
	[ ! -e "$TMP/last.in" ] || fail "command $((n + 1)) ran while all $n slots were held"
	[ "$(grep -c waiting "$TMP/last.err")" = 1 ] || fail "the waiter repeated its message within a minute: $(cat "$TMP/last.err")"
	touch "$TMP/$n.go"
	until_true "the waiter to take the freed slot" test -e "$TMP/last.in"
	touch "$TMP/last.go"
	wait "$last" || fail "the waiter failed"
	for ((i = 1; i < n; i++)); do
		! gone "${pids[i - 1]}" || fail "command $i ended early"
		touch "$TMP/$i.go"
	done
	wait "${pids[@]}" || fail "a holder failed"
	no_slots || fail "a slot outlived its holder"
}
case_two_by_default() { run_concurrency 2; }
case_count_from_env() {
	export CCM_WORK_SLOTS=1
	run_concurrency 1
}

case_bad_count() {
	local n status
	for n in 0 -1 03 two 1.5; do
		status=0
		CCM_WORK_SLOTS="$n" "$BASH" "$SLOT_SH" touch "$TMP/ran" 2>"$TMP/err" || status=$?
		[ "$status" = 2 ] && grep -q "CCM_WORK_SLOTS is '$n'" "$TMP/err" || fail "CCM_WORK_SLOTS=$n: exit $status, $(cat "$TMP/err")"
		[ ! -e "$TMP/ran" ] || fail "CCM_WORK_SLOTS=$n ran the command"
	done
}

case_exit_status() {
	local status=0
	"$BASH" "$SLOT_SH" sh -c 'exit 7' || status=$?
	[ "$status" = 7 ] || fail "exit status $status, not 7"
	no_slots || fail "a failed command kept its slot"
}

# With the only slot held, a call nested in it (also from a process group of its own, as make's parallel jobs are) runs
# at once and takes no other; a CCM_WORK_SLOT_HELD naming a dead holder takes a slot as usual.
case_nested() {
	local dead p
	export CCM_WORK_SLOTS=1
	spawn sh -c "'$BASH' '$SLOT_SH' sh -c 'ls \"$CCM_WORK_SLOTS_DIR\" >\"$TMP/nested\"' &&
		perl -e 'setpgrp(0, 0); exec @ARGV' '$BASH' '$SLOT_SH' touch '$TMP/own-group'"
	p=$!
	until_true "the nested calls" gone "$p"
	wait "$p" || fail "a nested call failed"
	[ "$(cat "$TMP/nested")" = slot-1 ] || fail "under a nested call the slots were: $(cat "$TMP/nested")"
	[ -e "$TMP/own-group" ] || fail "a nested call from another process group did not run"
	sh -c 'exit 0' &
	dead=$!
	wait "$dead"
	CCM_WORK_SLOT_HELD="$dead" "$BASH" "$SLOT_SH" sh -c "test -f '$CCM_WORK_SLOTS_DIR/slot-1/holder.'\$CCM_WORK_SLOT_HELD" ||
		fail "a stale CCM_WORK_SLOT_HELD skipped the slots"
}

# Slots left by a dead holder, a recycled pid and a holder killed before it wrote its name are all taken again.
case_reclaim() {
	local dead slot
	export CCM_WORK_SLOTS=3
	sh -c 'exit 0' &
	dead=$!
	wait "$dead"
	mkdir -p "$CCM_WORK_SLOTS_DIR/slot-1" "$CCM_WORK_SLOTS_DIR/slot-2" "$CCM_WORK_SLOTS_DIR/slot-3"
	printf 'pid=%s\npstart=Thu Jan 1 00:00:00 1970\n' "$dead" >"$CCM_WORK_SLOTS_DIR/slot-1/holder.$dead"
	sleep 300 &
	printf 'pid=%s\npstart=Thu Jan 1 00:00:00 1970\n' "$!" >"$CCM_WORK_SLOTS_DIR/slot-2/holder.$!"
	run_concurrency 3
}

# A holder killed outright leaves its slot to its command, which keeps it until it ends.
case_killed_holder() {
	local a b
	export CCM_WORK_SLOTS=1
	spawn sh -c "$(held_open a)"
	a=$!
	until_true "the command to start" test -e "$TMP/a.in"
	orphans="$(sed -n 's/^group=//p' "$CCM_WORK_SLOTS_DIR/slot-1/holder.$a")"
	[ -n "$orphans" ] || fail "the holder file records no command group"
	kill -KILL "$a"
	wait "$a" 2>/dev/null || true
	spawn touch "$TMP/b.in" 2>/dev/null
	b=$!
	sleep 1.3
	[ ! -e "$TMP/b.in" ] || fail "the slot was reclaimed while the killed holder's command still ran"
	touch "$TMP/a.go"
	until_true "the waiter after the orphaned command" gone "$b"
	wait "$b" || fail "the waiter failed"
	no_slots || fail "the slot outlived the waiter"
}

# Each signal to the holder reaches the command's whole group, and the slot frees only after its last process. perl gives
# the sleep back the INT and QUIT that sh starts a background job ignoring, and only then names its pid.
run_signal() {
	local sig="$1" p status=0
	perl -e '$SIG{HUP} = "DEFAULT"; exec @ARGV' "$BASH" "$SLOT_SH" \
		sh -c "(trap '' HUP INT QUIT TERM; touch '$TMP/up'; sleep 0.5; ls '$CCM_WORK_SLOTS_DIR' >'$TMP/last') & perl -e '\$SIG{INT} = \$SIG{QUIT} = \"DEFAULT\"; open my \$f, \">\", shift; print \$f \$\$; close \$f; exec @ARGV' '$TMP/sleeper' sleep 30 & wait" &
	p=$!
	until_true "the $sig command" test -e "$TMP/up"
	until_true "the $sig command's child" test -s "$TMP/sleeper"
	kill -"$sig" "$p"
	until_true "the holder to end on $sig" gone "$p"
	wait "$p" || status=$?
	[ "$status" -gt 128 ] || fail "$sig: exit status $status"
	[ "$(cat "$TMP/last" 2>/dev/null)" = slot-1 ] || fail "$sig freed the slot before the command's last process ended"
	gone "$(cat "$TMP/sleeper")" || fail "$sig did not reach the command's child"
	no_slots || fail "$sig left the slot behind"
}
case_sig_HUP() { run_signal HUP; }
case_sig_INT() { run_signal INT; }
case_sig_QUIT() { run_signal QUIT; }
case_sig_TERM() { run_signal TERM; }

# A TERM while waiting ends the waiter and touches no slot.
case_signal_while_waiting() {
	local a b
	export CCM_WORK_SLOTS=1
	spawn sh -c "$(held_open a)"
	a=$!
	until_true "the holder" test -e "$TMP/a.in"
	spawn touch "$TMP/b.in" 2>"$TMP/b.err"
	b=$!
	until_true "the waiter to wait" grep -q waiting "$TMP/b.err"
	kill -TERM "$b"
	until_true "the waiter to end" gone "$b"
	[ -f "$CCM_WORK_SLOTS_DIR/slot-1/holder.$a" ] || fail "ending a waiter freed the holder's slot"
	touch "$TMP/a.go"
	wait "$a" || fail "the holder failed"
	[ ! -e "$TMP/b.in" ] || fail "the ended waiter's command ran"
}

# make test and make test-client run _test and _test-client only through work-slot.sh: against a stub that runs nothing,
# a recipe that bypasses it leaves a cargo marker, and `make -n` does not reach even the stub.
case_makefile_targets() {
	local fx="$TMP/make" t out
	mkdir -p "$fx/scripts" "$fx/bin" "$fx/client"
	cp "$REPO/Makefile" "$fx/Makefile"
	printf '#!/bin/sh\necho "$*" >"%s/slot-args"\n' "$fx" >"$fx/scripts/work-slot.sh"
	printf '#!/bin/sh\necho "cargo $*" >>"%s/cargo-ran"\n' "$fx" >"$fx/bin/cargo"
	chmod +x "$fx/scripts/work-slot.sh" "$fx/bin/cargo"
	for t in test test-client; do
		rm -f "$fx/slot-args"
		out="$(env -u MAKEFLAGS -u MFLAGS -u MAKELEVEL PATH="$fx/bin:$PATH" make -n -C "$fx" "$t" </dev/null 2>&1)" || fail "make -n $t: $out"
		[ ! -e "$fx/slot-args" ] || fail "make -n $t took a slot; keep + and \$(MAKE) out of its recipe line"
		out="$(env -u MAKEFLAGS -u MFLAGS -u MAKELEVEL PATH="$fx/bin:$PATH" make -s -C "$fx" "$t" </dev/null 2>&1)" || fail "make $t: $out"
		[ -f "$fx/slot-args" ] || fail "make $t did not go through scripts/work-slot.sh; make its recipe @\$(WORK): $out"
		case "$(cat "$fx/slot-args")" in
		"--label make $t "*" --no-print-directory _$t") ;;
		*) fail "make $t ran work-slot.sh with '$(cat "$fx/slot-args")'" ;;
		esac
	done
	[ ! -e "$fx/cargo-ran" ] || fail "cargo ran outside a work slot: $(cat "$fx/cargo-ran")"
}

case_pids=()
case_names=()
for name in $(declare -F | sed -n 's/^declare -f \(case_[A-Za-z_]*\)$/\1/p'); do
	mkdir "$TMP/$name"
	(
		TMP="$TMP/$name"
		export CCM_WORK_SLOTS_DIR="$TMP/slots"
		# The command group of a holder the test killed outright, which no job of this shell leads.
		orphans=""
		trap 'rc=$?; jobs -p | xargs kill 2>/dev/null || true; for g in $orphans; do kill -- -"$g" 2>/dev/null || true; done; exit $rc' EXIT
		"$name"
	) >"$TMP/$name.log" 2>&1 </dev/null &
	case_pids+=("$!")
	case_names+=("$name")
done
[ "${#case_names[@]}" -ge 13 ] || fail "found only these cases: ${case_names[*]}"

failed=0
for ((i = 0; i < ${#case_pids[@]}; i++)); do
	wait "${case_pids[i]}" || { echo "--- ${case_names[i]}" >&2; cat "$TMP/${case_names[i]}.log" >&2; failed=$((failed + 1)); }
done
[ "$failed" -eq 0 ] || fail "$failed of ${#case_pids[@]} cases failed (above)"
echo "work_slot_test: ok"
