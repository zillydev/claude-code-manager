#!/usr/bin/env bash
# test-lock.sh on a throwaway lock path: a second holder waits (naming the first) and runs after it, the command's
# exit status comes back, a dead or recycled holder pid and a nameless lock are reclaimed with exactly one waiter in at
# a time while a failing ps never frees a live lock, a stalled reaper keeps the reap mutex (which a release waits for)
# and a killed one frees it, TERM, INT, HUP and QUIT stop the whole command (one sent during the spawn too) and release
# the lock after its last process, a holder killed outright keeps the lock until its command ends (a nested call inside
# that command still running straight through), an unmakeable lock path fails, a nested call under the holder runs
# straight through, and the Makefile's heavy client targets run their bodies only through it.
# test-lock.sh runs under this test's own bash, and a run under another bash runs again under /bin/bash (macOS's 3.2).
set -euo pipefail

if [ -z "${TEST_LOCK_TEST_INNER:-}" ] && [ -x /bin/bash ] &&
	[ "$(/bin/bash -c 'echo "$BASH_VERSION"')" != "$BASH_VERSION" ]; then
	OUTER_TMP="$(mktemp -d)"
	trap 'jobs -p | xargs kill 2>/dev/null || true; rm -rf "$OUTER_TMP"' EXIT
	TEST_LOCK_TEST_INNER=1 /bin/bash "$0" "$@" >"$OUTER_TMP/sys.log" 2>&1 &
	p_sys=$!
	TEST_LOCK_TEST_INNER=1 "$BASH" "$0" "$@" >"$OUTER_TMP/cur.log" 2>&1 &
	p_cur=$!
	rc_sys=0
	wait "$p_sys" || rc_sys=$?
	rc_cur=0
	wait "$p_cur" || rc_cur=$?
	if [ "$rc_sys" != 0 ]; then
		cat "$OUTER_TMP/sys.log" >&2
		echo "test_lock_test: failed under /bin/bash (above)" >&2
		exit 1
	fi
	if [ "$rc_cur" != 0 ]; then
		cat "$OUTER_TMP/cur.log" >&2
		echo "test_lock_test: failed under $BASH (above)" >&2
		exit 1
	fi
	cat "$OUTER_TMP/cur.log"
	exit 0
fi

LOCK_SH="$(cd "$(dirname "$0")/../.." && pwd -P)/scripts/test-lock.sh"
TMP="$(mktemp -d)"
cleanup_root() {
	jobs -p | xargs kill 2>/dev/null || true
	rm -rf "$TMP"
}
trap cleanup_root EXIT
fail() { echo "test_lock_test: $*" >&2; exit 1; }

unset CCM_HEAVY_LOCK_HELD
export CCM_HEAVY_LOCK_POLL_S=0.03 CCM_HEAVY_LOCK_GRACE_S=1

# The test's own poll for a state another process reaches; 10 s bounds every wait.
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
holder_is() { [ -f "$LOCK/holder.$1" ]; }
# Runs test-lock.sh as this script's background job, which starts with INT and QUIT ignored for it to undo.
spawn() { "$BASH" "$LOCK_SH" "$@" & }
dead_pid() { sh -c 'exit 0' & local p=$!; wait "$p"; echo "$p"; }
# Also the command group of a holder the test killed outright, which no job of this shell leads.
cleanup_case() {
	jobs -p | xargs kill 2>/dev/null || true
	for g in $orphans; do kill -- -"$g" 2>/dev/null || true; done
}

# Mutual exclusion: B waits, names A's pid, checkout and label, and runs only after A ends.
case_mutual_exclusion() {
	local log="$TMP/order" a b
	spawn --label "make test-client" sh -c "echo A-start >>'$log'; until [ -e '$TMP/go' ]; do sleep 0.02; done; echo A-end >>'$log'"
	a=$!
	until_true "A to hold the lock" holder_is "$a"
	spawn --label B sh -c "echo B >>'$log'" 2>"$TMP/b.err"
	b=$!
	until_true "B's waiting message" grep -q 'waiting for the heavy-test lock' "$TMP/b.err"
	grep -q "held by pid $a (checkout $(pwd -P), make test-client) since " "$TMP/b.err" || fail "B's message: $(cat "$TMP/b.err")"
	[ "$(grep -c waiting "$TMP/b.err")" = 1 ] || fail "B repeated its message within a minute: $(cat "$TMP/b.err")"
	grep -q B "$log" && fail "B ran while A held the lock"
	touch "$TMP/go"
	wait "$a" "$b"
	[ "$(tr '\n' ' ' <"$log")" = "A-start A-end B " ] || fail "order: $(cat "$log")"
	[ ! -e "$LOCK" ] || fail "the lock outlived its holders"
}

# Exit status comes back and the lock is released.
case_exit_status() {
	local status
	set +e
	"$BASH" "$LOCK_SH" sh -c 'exit 7'
	status=$?
	set -e
	[ "$status" = 7 ] || fail "exit status $status, not 7"
	[ ! -e "$LOCK" ] || fail "the lock outlived a failed command"
}

# A dead holder and a live recycled pid (here one whose command even names test-lock) are both reclaimed, the live one
# long before it ends.
case_reclaim_dead_and_recycled() {
	local pid p
	for pid in "$(dead_pid)" recycled; do
		if [ "$pid" = recycled ]; then
			(exec -a test-lock-imposter sleep 300) &
			pid=$!
		fi
		mkdir "$LOCK"
		printf 'pid=%s\npstart=Thu Jan 1 00:00:00 1970\ncheckout=/gone\ntarget=x\nstarted=then\n' "$pid" >"$LOCK/holder.$pid"
		spawn true
		p=$!
		until_true "holder $pid to be reclaimed" gone "$p"
		wait "$p" || fail "reclaiming holder $pid failed"
		[ ! -e "$LOCK" ] || fail "the lock outlived the reclaiming command"
		kill "$pid" 2>/dev/null || true
	done
}

# A dead holder's pid recycled as a waiter (here by exec, keeping its start time too) is no holder, for that waiter or
# for another one.
case_recycled_waiter() {
	local p q
	bash -c 'mkdir "$1"; printf "pid=%s\npstart=%s\n" $$ "$(LC_ALL=C ps -o lstart= -p $$ | tr -s " ")" >"$1/holder.$$"; exec "$3" "$2" true' \
		_ "$LOCK" "$LOCK_SH" "$BASH" &
	p=$!
	spawn true 2>/dev/null
	q=$!
	until_true "the recycled waiter" gone "$p"
	until_true "the other waiter" gone "$q"
	if ! wait "$p" || ! wait "$q"; then fail "a waiter on its own recycled pid failed"; fi
	[ ! -e "$LOCK" ] || fail "the lock outlived the waiters on a recycled pid"
}

# A live holder stays the holder while ps fails for its pid.
case_fail_ps() {
	local log="$TMP/failps.log" a b
	mkdir "$TMP/failps"
	# shellcheck disable=SC2016 # the shim's own $* and $SHIM_* expand when it runs
	printf '#!/bin/sh\ncase " $* " in *" $SHIM_FAIL "*) : >"$SHIM_MARKER"; exit 1 ;; esac\nexec /bin/ps "$@"\n' >"$TMP/failps/ps"
	chmod +x "$TMP/failps/ps"
	spawn sh -c "echo A-in >>'$log'; i=0; while [ ! -e '$TMP/ps-failed' ] && [ \$i -lt 250 ]; do sleep 0.02; i=\$((i + 1)); done; sleep 0.15; echo A-out >>'$log'"
	a=$!
	until_true "A to hold the lock" holder_is "$a"
	PATH="$TMP/failps:$PATH" SHIM_FAIL="$a" SHIM_MARKER="$TMP/ps-failed" spawn sh -c "echo B-in >>'$log'" 2>/dev/null
	b=$!
	wait "$a" "$b"
	[ -e "$TMP/ps-failed" ] || fail "the failing ps shim was never hit while A held the lock"
	[ "$(tr '\n' ' ' <"$log")" = "A-in A-out B-in " ] || fail "a failing ps let B in: $(cat "$log")"
}

# A lock naming no holder is reclaimed after the grace, not before.
case_nameless_grace() {
	local start
	mkdir "$LOCK"
	start=$(date +%s)
	"$BASH" "$LOCK_SH" true
	[ $(($(date +%s) - start)) -ge 1 ] || fail "a nameless lock was reclaimed inside its grace"
}

# Three waiters on one stale lock, held by a live pid that is no test-lock.sh: a ps shim answers the question about
# that pid late by arrival (arrivals FROM..FROM+2, 0.25 s apart), so with FROM=1 the later waiters judge the lock stale
# after the first has reclaimed and retaken it, and with FROM=4 every waiter has judged it stale before any reclaims.
run_three_waiters() {
	local from="$1" inside stale pids w failed asked
	mkdir "$TMP/bin" "$TMP/arrivals" "$LOCK"
	cat >"$TMP/bin/ps" <<'SHIM'
#!/bin/sh
case " $* " in *" $SHIM_STALE "*) ;; *) exec /bin/ps "$@" ;; esac
n=1
until mkdir "$SHIM_DIR/arrival.$n" 2>/dev/null; do n=$((n + 1)); done
# No waiter's first question (1..3) is answered before all three have asked, however late one starts; with FROM=4 the
# next three (4..6) wait for each other too, so every waiter has judged the lock stale before any reclaims.
target=""
if [ "$n" -le 3 ]; then target=3; elif [ "$SHIM_FROM" = 4 ] && [ "$n" -le 6 ]; then target=6; fi
if [ -n "$target" ]; then
	i=0
	while [ ! -d "$SHIM_DIR/arrival.$target" ] && [ "$i" -lt 500 ]; do sleep 0.02; i=$((i + 1)); done
fi
k=$((n - SHIM_FROM + 1))
if [ "$k" -ge 1 ] && [ "$k" -le 3 ]; then sleep "$(awk -v k="$k" 'BEGIN { print k * 0.25 }')"; fi
exec /bin/ps "$@"
SHIM
	chmod +x "$TMP/bin/ps"
	# shellcheck disable=SC2016 # $0 is the directory each waiter's sh -c is given
	inside='mkdir "$0/inside" || echo OVERLAP >>"$0/runs"; echo in >>"$0/runs"; sleep 0.6; rmdir "$0/inside"'
	sleep 300 &
	stale=$!
	echo "pid=$stale" >"$LOCK/holder.$stale"
	pids=""
	for w in 1 2 3; do
		PATH="$TMP/bin:$PATH" SHIM_STALE="$stale" SHIM_DIR="$TMP/arrivals" SHIM_FROM="$from" spawn sh -c "$inside" "$TMP" 2>/dev/null
		pids="$pids $!"
	done
	failed=""
	for w in $pids; do wait "$w" || failed=1; done
	kill "$stale" 2>/dev/null || true
	grep -q OVERLAP "$TMP/runs" && fail "FROM=$from: two waiters held the reclaimed lock at once"
	[ -z "$failed" ] || fail "FROM=$from: a waiter failed"
	[ "$(grep -c in "$TMP/runs")" = 3 ] || fail "FROM=$from: $(grep -c in "$TMP/runs") of 3 waiters ran"
	asked="$(find "$TMP/arrivals" -mindepth 1 -maxdepth 1 | wc -l | tr -d ' ')"
	[ "$asked" -ge "$((from + 2))" ] || fail "FROM=$from: the shim saw $asked questions"
	[ ! -e "$LOCK" ] || fail "FROM=$from: the lock outlived its waiters"
}
case_three_waiters_from_1() { run_three_waiters 1; }
case_three_waiters_from_4() { run_three_waiters 4; }

# A stale lock (held by a live pid that is no test-lock.sh) and waiter A, leading its own group, stopped inside its reap:
# a ps shim holds A's second question about that pid, the one asked under the reap mutex, until reap-go exists.
pause_a_reaper() {
	mkdir "$TMP/bin" "$LOCK"
	cat >"$TMP/bin/ps" <<'SHIM'
#!/bin/sh
case " $* " in *" $SHIM_STALE "*) ;; *) exec /bin/ps "$@" ;; esac
echo asked >>"$SHIM_ASKED"
if [ "$(wc -l <"$SHIM_ASKED")" -eq "${SHIM_PAUSE_AT:-0}" ]; then
	: >"$SHIM_DIR/paused"
	i=0
	until [ -e "$SHIM_DIR/reap-go" ] || [ "$i" -ge 1500 ]; do sleep 0.02; i=$((i + 1)); done
fi
exec /bin/ps "$@"
SHIM
	chmod +x "$TMP/bin/ps"
	sleep 300 &
	export SHIM_STALE=$! SHIM_DIR="$TMP"
	echo "pid=$SHIM_STALE" >"$LOCK/holder.$SHIM_STALE"
	PATH="$TMP/bin:$PATH" SHIM_ASKED="$TMP/a.asked" SHIM_PAUSE_AT=2 perl -e 'setpgrp(0, 0) or die "setpgrp: $!"; exec @ARGV' \
		"$BASH" "$LOCK_SH" sh -c "echo A-in >>'$TMP/reaps'; sleep 0.3; echo A-out >>'$TMP/reaps'" &
	reaper=$!
	orphans="$orphans $reaper"
	until_true "A to stop inside its reap" test -e "$TMP/paused"
}

# A live reaper keeps the reap mutex however long it stalls: waiter B, whose clock runs an hour ahead, asks again and again
# but neither reaps the lock nor runs, and the resumed reaper removes no lock taken since.
case_stalled_reaper_keeps_the_mutex() {
	local reaper b order
	pause_a_reaper
	mkdir "$TMP/late"
	printf '#!/bin/sh\n[ "$*" = +%%s ] || exec /bin/date "$@"\necho $(($(/bin/date +%%s) + 3600))\n' >"$TMP/late/date"
	chmod +x "$TMP/late/date"
	PATH="$TMP/late:$TMP/bin:$PATH" SHIM_ASKED="$TMP/b.asked" spawn sh -c "echo B-in >>'$TMP/reaps'; sleep 0.3; echo B-out >>'$TMP/reaps'" 2>/dev/null
	b=$!
	b_asked_or_ran() { [ -e "$TMP/reaps" ] || [ "$(cat "$TMP/b.asked" 2>/dev/null | wc -l)" -ge 6 ]; }
	until_true "B to try the reap mutex" b_asked_or_ran
	[ ! -e "$TMP/reaps" ] || fail "B took the reap mutex of a live reaper"
	touch "$TMP/reap-go"
	wait "$reaper" "$b" || fail "a waiter failed after the stalled reap"
	order="$(tr '\n' ' ' <"$TMP/reaps")"
	case "$order" in "A-in A-out B-in B-out " | "B-in B-out A-in A-out ") ;; *) fail "order after the stalled reap: $order" ;; esac
	[ ! -e "$LOCK" ] || fail "the lock outlived the waiters after a stalled reap"
}

# A reaper killed mid-reap leaves no mutex behind: the next waiter reaps the lock at once.
case_killed_reaper_frees_the_mutex() {
	local reaper b
	pause_a_reaper
	kill -KILL -- -"$reaper"
	wait "$reaper" 2>/dev/null || true
	spawn true 2>/dev/null
	b=$!
	until_true "B to reap the lock a killed reaper left" gone "$b"
	wait "$b" || fail "B failed after the killed reaper"
	[ ! -e "$LOCK" ] || fail "the lock outlived B after a killed reaper"
}

# Each signal reaches the command, and the lock is released only once it has ended, with its exit status.
run_signal_case() {
	local sig="$1" p status
	# Set s before signalling readiness and keep sh alive past wait if the group signal kills sleep before the trap runs.
	# Reset HUP to DEFAULT for the HUP case so non-interactive runners that ignore SIGHUP still let bash 3.2 trap it.
	if [ "$sig" = HUP ]; then
		perl -e '$SIG{HUP} = "DEFAULT"; exec @ARGV' "$BASH" "$LOCK_SH" \
			sh -c "trap 'kill \$s 2>/dev/null; sleep 0.15; echo $sig-ended >\"$TMP/child\"; exit 3' TERM INT HUP QUIT; sleep 30 & s=\$!; echo up >'$TMP/child'; wait; sleep 1" &
	else
		spawn sh -c "trap 'kill \$s 2>/dev/null; sleep 0.15; echo $sig-ended >\"$TMP/child\"; exit 3' TERM INT HUP QUIT; sleep 30 & s=\$!; echo up >'$TMP/child'; wait; sleep 1"
	fi
	p=$!
	until_true "the $sig holder" holder_is "$p"
	until_true "the $sig command" grep -qs up "$TMP/child"
	kill -"$sig" "$p"
	set +e
	wait "$p"
	status=$?
	set -e
	[ "$status" = 3 ] || fail "$sig: exit status $status, not the command's 3"
	[ "$(cat "$TMP/child")" = "$sig-ended" ] || fail "$sig: the lock was released before the command ended"
	[ ! -e "$LOCK" ] || fail "$sig left the lock behind"
}
case_sig_TERM() { run_signal_case TERM; }
case_sig_INT() { run_signal_case INT; }
case_sig_HUP() { run_signal_case HUP; }
case_sig_QUIT() { run_signal_case QUIT; }

# AT LINE: puts a copy of test-lock.sh in $TMP/spliced whose lock-lib.sh also runs LINE right after its one line AT, for a
# window too short to hit from outside.
splice() {
	mkdir "$TMP/spliced"
	cp "$LOCK_SH" "$TMP/spliced/"
	SPLICE_AT="$1" SPLICE_LINE="$2" awk '{ print; sub(/^\t+/, "") } $0 == ENVIRON["SPLICE_AT"] { print ENVIRON["SPLICE_LINE"]; n++ } END { exit n != 1 }' \
		"$(dirname "$LOCK_SH")/lock-lib.sh" >"$TMP/spliced/lock-lib.sh" || fail "lock-lib.sh does not have the line '$1' exactly once"
}

# Waiter W stalls each time it has read who holds the lock: first on a dead holder, while H2 reaps the lock and takes it,
# then under the reap mutex on H2, while H2 ends and H3 waits. What W then judges stale is never H3's lock.
case_release_waits_for_a_reaper() {
	local dead w h2 h3 order log="$TMP/release.log"
	# shellcheck disable=SC2016 # lock-lib.sh's own variables
	splice 'f="$(holder_file)"' '[ -z "${STALL_DIR:-}" ] || { asks=$((${asks:-0} + 1)); : >"$STALL_DIR/stalled.$asks"; i=0; until [ "$asks" -gt 2 ] || [ -e "$STALL_DIR/go.$asks" ] || [ "$i" -ge 1500 ]; do sleep 0.02; i=$((i + 1)); done; }'
	mkdir "$LOCK"
	dead="$(dead_pid)"
	printf 'pid=%s\npstart=Thu Jan 1 00:00:00 1970\n' "$dead" >"$LOCK/holder.$dead"
	STALL_DIR="$TMP" "$BASH" "$TMP/spliced/test-lock.sh" sh -c "echo W-in >>'$log'; sleep 0.3; echo W-out >>'$log'" 2>/dev/null &
	w=$!
	until_true "W to stall on the dead holder" test -e "$TMP/stalled.1"
	spawn sh -c "i=0; until [ -e '$TMP/h2-go' ] || [ \$i -ge 1500 ]; do sleep 0.02; i=\$((i + 1)); done" 2>/dev/null
	h2=$!
	until_true "H2 to take the lock" holder_is "$h2"
	touch "$TMP/go.1"
	until_true "W to stall on H2 inside its reap" test -e "$TMP/stalled.2"
	# H3 gives W a second to barge in, then says whether the lock is still its own.
	spawn sh -c "echo H3-in >>'$log'; touch '$TMP/h3-in'; i=0; until grep -q W-in '$log' || [ \$i -ge 50 ]; do sleep 0.02; i=\$((i + 1)); done
		[ -f '$LOCK/holder.'\$CCM_HEAVY_LOCK_HELD ] || echo H3-lost >>'$log'; echo H3-out >>'$log'" 2>"$TMP/h3.err"
	h3=$!
	until_true "H3 to wait on H2" grep -q "held by pid $h2 " "$TMP/h3.err"
	touch "$TMP/h2-go"
	h2_blocked_or_h3_in() { [ -e "$TMP/h3-in" ] || pgrep -P "$h2" perl >/dev/null; }
	until_true "H2 to wait for the reaper, or H3 to take the lock" h2_blocked_or_h3_in
	touch "$TMP/go.2"
	wait "$h2" "$h3" || fail "a holder failed beside a stalled reaper"
	wait "$w" || fail "the stalled reaper failed"
	order="$(tr '\n' ' ' <"$log")"
	case "$order" in "H3-in H3-out W-in W-out " | "W-in W-out H3-in H3-out ") ;; *) fail "a reaper stalled on the previous holder removed a live lock: $order" ;; esac
	[ ! -e "$LOCK" ] || fail "the lock outlived its holders beside a stalled reaper"
}

# A command that ends while the signal trap still runs keeps its own exit status, though the trap cut the wait short.
case_status_across_a_slow_trap() {
	local p status
	# shellcheck disable=SC2016 # lock-lib.sh's own variables
	splice 'kill -"$1" -- -"$child" 2>/dev/null' 'while kill -0 "$child" 2>/dev/null; do sleep 0.02; done; : >"$TRAP_OUTLASTED"'
	TRAP_OUTLASTED="$TMP/outlasted" "$BASH" "$TMP/spliced/test-lock.sh" \
		sh -c "trap 'exit 3' TERM; echo up >'$TMP/child'; while :; do sleep 0.02; done" &
	p=$!
	until_true "the command" grep -qs up "$TMP/child"
	kill -TERM "$p"
	set +e
	wait "$p"
	status=$?
	set -e
	[ -e "$TMP/outlasted" ] || fail "the trap did not outlast the command"
	[ "$status" = 3 ] || fail "exit status $status, not the command's 3"
	[ ! -e "$LOCK" ] || fail "a slow trap left the lock behind"
}

# The command starts though the holder stalls halfway through writing it `go`, as one short of CPU does.
case_split_go() {
	local status=0
	# shellcheck disable=SC2016 # lock-lib.sh's own variables
	splice '} >"$LOCK/.holder.$$" && mv "$LOCK/.holder.$$" "$LOCK/holder.$$"' 'printf g >&8; sleep 2.2; echo() { builtin echo o; }'
	"$BASH" "$TMP/spliced/test-lock.sh" sh -c "touch '$TMP/split-ran'; exit 7" || status=$?
	[ "$status" = 7 ] && [ -e "$TMP/split-ran" ] || fail "a go written in two parts: exit status $status, not the command's 7"
	[ ! -e "$LOCK" ] || fail "a go written in two parts left the lock behind"
}

# A holder killed outright before it says `go` takes the waiting subshell with it, and the command never starts.
case_holder_killed_in_spawn() {
	# shellcheck disable=SC2016 # lock-lib.sh's own variables
	splice 'set +m' 'echo "$child" >"$SPAWNED_PID"; kill -KILL $$'
	SPAWNED_PID="$TMP/spawned.pid" "$BASH" "$TMP/spliced/test-lock.sh" touch "$TMP/killed-ran" 2>/dev/null || true
	until_true "the subshell of a killed holder to end" gone "$(cat "$TMP/spawned.pid")"
	[ ! -e "$TMP/killed-ran" ] || fail "the command of a holder killed before its go ran"
	"$BASH" "$LOCK_SH" true || fail "the lock of a holder killed in its spawn was not reclaimed"
}

# A signal during the spawn, before the fork or just after it, stops the command before it starts.
run_spawn_signal_case() {
	local at="$1" status
	# shellcheck disable=SC2016 # lock-lib.sh's own $$
	splice "$at" 'kill -HUP $$'
	for _ in 1 2 3 4 5; do
		set +e
		perl -e '$SIG{HUP} = "DEFAULT"; exec @ARGV' "$BASH" "$TMP/spliced/test-lock.sh" sh -c "sleep 1; touch '$TMP/spawn-ran'"
		status=$?
		set -e
		[ "$status" = 129 ] && [ ! -e "$TMP/spawn-ran" ] || fail "HUP at '$at': exit status $status, and the command ran on"
		[ ! -e "$LOCK" ] || fail "HUP at '$at' left the lock behind"
	done
}
case_spawn_signal_pre() { run_spawn_signal_case 'spawning=1'; }
case_spawn_signal_post() { run_spawn_signal_case 'child=$!'; }

# TERM to the holder alone reaches every process of the command, though the shell running them dies on it without
# passing it on, and the lock outlives the one that ignores it.
case_orphan_ignores_term() {
	local p
	# The process that ignores TERM says so before the test sends it, then holds on until the test has looked at the lock.
	spawn sh -c "(trap '' TERM; touch '$TMP/ignoring'; i=0; until [ -e '$TMP/last-go' ] || [ \$i -ge 1500 ]; do sleep 0.02; i=\$((i + 1)); done; touch '$TMP/last') &
		sleep 30 & echo \$! >'$TMP/orphan'; wait"
	p=$!
	until_true "the orphaning holder" holder_is "$p"
	until_true "the orphaning command" test -s "$TMP/orphan"
	until_true "the command's process to ignore TERM" test -e "$TMP/ignoring"
	kill -TERM "$p"
	until_true "TERM to reach a process the command's shell left behind" gone "$(cat "$TMP/orphan")"
	sleep 0.1
	holder_is "$p" || fail "TERM released the lock while a process of the command still ran"
	touch "$TMP/last-go"
	until_true "the holder to end long before its 30 s orphan" gone "$p"
	wait "$p" || true
	[ -e "$TMP/last" ] || fail "TERM released the lock before the command's last process ended"
	[ ! -e "$LOCK" ] || fail "TERM to an orphaning command left the lock behind"
}

# A holder killed outright (no trap runs) while its command still runs: the command's group keeps the lock past the grace,
# so B runs only after A's command ends, and a nested call from inside that command still runs straight through.
case_killed_holder() {
	local log="$TMP/killed.log" a b
	spawn sh -c "echo \$\$ >'$TMP/a.pid'; echo A-in >>'$log'; until [ -e '$TMP/a-go' ]; do sleep 0.02; done; '$BASH' '$LOCK_SH' sh -c 'echo A-nested >>\"$log\"'; echo A-out >>'$log'"
	a=$!
	until_true "A to hold the lock" holder_is "$a"
	until_true "A's command to start" grep -qs A-in "$log"
	# A's command leads its own group (test-lock.sh spawns it under set -m).
	orphans="$(cat "$TMP/a.pid")"
	[ "$(ps -o pgid= -p "$orphans" | tr -d ' ')" = "$orphans" ] || fail "A's command does not lead its own group"
	grep -q '^group=' "$LOCK/holder.$a" || fail "A's holder file records no command group: $(cat "$LOCK/holder.$a")"
	kill -KILL "$a"
	wait "$a" 2>/dev/null || true
	spawn sh -c "echo B-in >>'$log'" 2>/dev/null
	b=$!
	sleep 1.2
	grep -q B-in "$log" && fail "B ran while the killed holder's command still ran: $(cat "$log")"
	touch "$TMP/a-go"
	until_true "B after A's command" gone "$b"
	wait "$b" || fail "B failed after the killed holder's command ended"
	[ "$(tr '\n' ' ' <"$log")" = "A-in A-nested A-out B-in " ] || fail "order after a killed holder: $(cat "$log")"
	[ ! -e "$LOCK" ] || fail "the lock outlived B"
}

# A dead holder whose recorded group is live but whose group start time went unrecorded (ps failed then) still holds:
# the waiter runs only once that group ends.
case_unstamped_group() {
	local g dead p
	perl -e 'setpgrp(0, 0) or die "setpgrp: $!"; exec @ARGV' sleep 300 &
	g=$!
	orphans="$orphans $g"
	until_true "the group to have its leader" kill -0 -- -"$g"
	mkdir "$LOCK"
	dead="$(dead_pid)"
	printf 'pid=%s\npstart=Thu Jan 1 00:00:00 1970\ngroup=%s\ngstart=\n' "$dead" "$g" >"$LOCK/holder.$dead"
	spawn sh -c "echo ran >'$TMP/unstamped'" 2>"$TMP/p.err"
	p=$!
	until_true "the waiter to evaluate stale() on the unstamped group" grep -q 'waiting for the heavy-test lock' "$TMP/p.err"
	sleep 0.1
	[ ! -e "$TMP/unstamped" ] || fail "a live group with no recorded start time was taken for a recycled one"
	kill -- -"$g"
	until_true "the waiter after the unstamped group" gone "$p"
	wait "$p" || fail "the waiter failed after the unstamped group ended"
	[ -e "$TMP/unstamped" ] || fail "the waiter did not run once the group ended"
	[ ! -e "$LOCK" ] || fail "the lock outlived the waiter after the unstamped group"
}

# A lock path mkdir cannot make fails with mkdir's reason instead of spinning.
case_unmakeable_lock() {
	local p status
	CCM_HEAVY_LOCK="$TMP/no/such/dir/lock" spawn true 2>"$TMP/nolock.err"
	p=$!
	until_true "the unmakeable lock to fail" gone "$p"
	set +e
	wait "$p"
	status=$?
	set -e
	if [ "$status" != 1 ] || ! grep -q 'cannot make the lock' "$TMP/nolock.err"; then
		fail "an unmakeable lock: status $status, $(cat "$TMP/nolock.err")"
	fi
}

# A nested call under the holder runs straight through; a stale CCM_HEAVY_LOCK_HELD takes the lock as usual.
case_nested_and_stale_held() {
	local p
	spawn sh -c "'$BASH' '$LOCK_SH' --label inner sh -c 'echo inner >\"$TMP/nested\"'"
	p=$!
	until_true "the nested call" gone "$p"
	wait "$p" || fail "the nested call failed"
	[ "$(cat "$TMP/nested")" = inner ] || fail "the nested call did not run"
	CCM_HEAVY_LOCK_HELD="$(dead_pid)" "$BASH" "$LOCK_SH" sh -c "test -f '$LOCK/holder.'\$CCM_HEAVY_LOCK_HELD" \
		|| fail "a stale CCM_HEAVY_LOCK_HELD skipped the lock"
}

# The timed target (make perf, or its alias perf-client) runs its _perf body only through test-lock.sh, labelled
# `make perf`: against a stub lock that runs nothing, a recipe that bypasses the lock fails here or leaves a cargo marker.
case_makefile_targets() {
	local fx="$TMP/make" t out args recipe
	mkdir -p "$fx/scripts" "$fx/bin" "$fx/client"
	cp "$(dirname "$LOCK_SH")/../Makefile" "$fx/Makefile"
	printf '#!/bin/sh\necho "$*" >"%s/lock-args"\n' "$fx" >"$fx/scripts/test-lock.sh"
	printf '#!/bin/sh\necho "cargo $*" >>"%s/cargo-ran"\n' "$fx" >"$fx/bin/cargo"
	chmod +x "$fx/scripts/test-lock.sh" "$fx/bin/cargo"
	for t in perf perf-client; do
		rm -f "$fx/lock-args"
		out="$(env -u MAKEFLAGS -u MFLAGS -u MAKELEVEL PATH="$fx/bin:$PATH" make -s -C "$fx" "$t" </dev/null 2>&1)" \
			|| fail "make $t failed against the stub lock; its recipe must be only @+\$(HEAVY): $out"
		[ -f "$fx/lock-args" ] || fail "make $t did not go through scripts/test-lock.sh; make its recipe @+\$(HEAVY): $out"
		args="$(cat "$fx/lock-args")"
		case "$args" in
		"--label make perf "*" --no-print-directory _perf") ;;
		*) fail "make $t ran test-lock.sh with '$args', not --label 'make perf' MAKE --no-print-directory _perf" ;;
		esac
	done
	[ ! -e "$fx/cargo-ran" ] || fail "a client target ran cargo outside the heavy-test lock: $(cat "$fx/cargo-ran")"
	# Untimed client targets never queue behind another checkout's lock, so sibling worktrees build and test at once.
	for t in test-client _test-client _test test-live app install test-client-live build-client-app install-client-app; do
		recipe="$(env -u MAKEFLAGS -u MFLAGS -u MAKELEVEL make -n -C "$fx" "$t" </dev/null 2>&1)" || fail "make -n $t failed: $recipe"
		case "$recipe" in
		*test-lock.sh*) fail "make $t goes through scripts/test-lock.sh; nothing in it is timed, so run its body directly" ;;
		esac
	done
}

case_pids=()
case_names=()
run_case() {
	local name="$1"
	local case_tmp="$TMP/$name"
	mkdir -p "$case_tmp"
	(
		TMP="$case_tmp"
		export CCM_HEAVY_LOCK="$case_tmp/lock"
		LOCK="$CCM_HEAVY_LOCK"
		orphans=""
		trap 'rc=$?; cleanup_case; exit $rc' EXIT
		"$name"
	) >"$TMP/$name.log" 2>&1 </dev/null &
	case_pids+=("$!")
	case_names+=("$name")
}

for name in \
	case_mutual_exclusion \
	case_exit_status \
	case_reclaim_dead_and_recycled \
	case_recycled_waiter \
	case_fail_ps \
	case_nameless_grace \
	case_three_waiters_from_1 \
	case_three_waiters_from_4 \
	case_stalled_reaper_keeps_the_mutex \
	case_killed_reaper_frees_the_mutex \
	case_release_waits_for_a_reaper \
	case_sig_TERM \
	case_sig_INT \
	case_sig_HUP \
	case_sig_QUIT \
	case_status_across_a_slow_trap \
	case_split_go \
	case_holder_killed_in_spawn \
	case_spawn_signal_pre \
	case_spawn_signal_post \
	case_orphan_ignores_term \
	case_killed_holder \
	case_unstamped_group \
	case_unmakeable_lock \
	case_nested_and_stale_held \
	case_makefile_targets; do
	run_case "$name"
done

failed=0
i=0
while [ "$i" -lt "${#case_pids[@]}" ]; do
	if ! wait "${case_pids[$i]}"; then
		cat "$TMP/${case_names[$i]}.log" >&2
		failed=$((failed + 1))
	fi
	i=$((i + 1))
done
[ "$failed" -eq 0 ] || fail "$failed of ${#case_pids[@]} cases failed (above)"

echo "test_lock_test: ok"
