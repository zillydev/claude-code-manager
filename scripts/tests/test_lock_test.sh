#!/usr/bin/env bash
# test-lock.sh on a throwaway lock path: a second holder waits (naming the first) and runs after it, the command's
# exit status comes back, a dead or recycled holder pid and a nameless lock are reclaimed with exactly one waiter in at
# a time while a failing ps never frees a live lock, TERM, INT, HUP and QUIT stop the whole command (one sent during the
# spawn too) and release the lock after its last process, a holder killed outright keeps the lock until its command
# ends (a nested call inside that command still running straight through), an unmakeable lock path fails, a nested
# call under the holder runs straight through, and the Makefile's heavy client targets run their bodies only through it.
# test-lock.sh runs under this test's own bash, and a run under another bash runs again under /bin/bash (macOS's 3.2).
set -euo pipefail

if [ -z "${TEST_LOCK_TEST_INNER:-}" ] && [ -x /bin/bash ] &&
	[ "$(/bin/bash -c 'echo "$BASH_VERSION"')" != "$BASH_VERSION" ]; then
	TEST_LOCK_TEST_INNER=1 /bin/bash "$0" "$@" || { echo "test_lock_test: failed under /bin/bash (above)" >&2; exit 1; }
fi

LOCK_SH="$(cd "$(dirname "$0")/../.." && pwd -P)/scripts/test-lock.sh"
TMP="$(mktemp -d)"
# Also the command group of a holder the test killed outright, which no job of this shell leads.
orphans=""
cleanup() {
	jobs -p | xargs kill 2>/dev/null || true
	for g in $orphans; do kill -- -"$g" 2>/dev/null || true; done
	rm -rf "$TMP"
}
trap cleanup EXIT
fail() { echo "test_lock_test: $*" >&2; exit 1; }

unset CCM_HEAVY_LOCK_HELD
export CCM_HEAVY_LOCK="$TMP/lock" CCM_HEAVY_LOCK_POLL_S=0.05 CCM_HEAVY_LOCK_GRACE_S=1
LOCK="$CCM_HEAVY_LOCK"

# The test's own poll for a state another process reaches; 10 s bounds every wait.
until_true() {
	local what="$1"
	shift
	for _ in $(seq 200); do
		"$@" && return 0
		sleep 0.05
	done
	fail "timed out waiting for $what"
}
gone() { ! kill -0 "$1" 2>/dev/null; }
holder_is() { [ -f "$LOCK/holder.$1" ]; }
# Runs test-lock.sh as this script's background job, which starts with INT and QUIT ignored for it to undo.
spawn() { "$BASH" "$LOCK_SH" "$@" & }
dead_pid() { sh -c 'exit 0' & local p=$!; wait "$p"; echo "$p"; }

# Mutual exclusion: B waits, names A's pid, checkout and label, and runs only after A ends.
log="$TMP/order"
spawn --label "make test-client" sh -c "echo A-start >>'$log'; until [ -e '$TMP/go' ]; do sleep 0.05; done; echo A-end >>'$log'"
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

# Exit status comes back and the lock is released.
set +e
"$BASH" "$LOCK_SH" sh -c 'exit 7'
status=$?
set -e
[ "$status" = 7 ] || fail "exit status $status, not 7"
[ ! -e "$LOCK" ] || fail "the lock outlived a failed command"

# A dead holder and a live recycled pid (here one whose command even names test-lock) are both reclaimed, the live one
# long before it ends.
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

# A dead holder's pid recycled as a waiter (here by exec, keeping its start time too) is no holder, for that waiter or
# for another one.
bash -c 'mkdir "$1"; printf "pid=%s\npstart=%s\n" $$ "$(LC_ALL=C ps -o lstart= -p $$ | tr -s " ")" >"$1/holder.$$"; exec "$3" "$2" true' \
	_ "$LOCK" "$LOCK_SH" "$BASH" &
p=$!
spawn true 2>/dev/null
q=$!
until_true "the recycled waiter" gone "$p"
until_true "the other waiter" gone "$q"
if ! wait "$p" || ! wait "$q"; then fail "a waiter on its own recycled pid failed"; fi
[ ! -e "$LOCK" ] || fail "the lock outlived the waiters on a recycled pid"

# A live holder stays the holder while ps fails for its pid.
mkdir "$TMP/failps"
# shellcheck disable=SC2016 # the shim's own $* and $SHIM_FAIL expand when it runs
printf '#!/bin/sh\ncase " $* " in *" $SHIM_FAIL "*) exit 1 ;; esac\nexec /bin/ps "$@"\n' >"$TMP/failps/ps"
chmod +x "$TMP/failps/ps"
log="$TMP/failps.log"
spawn sh -c "echo A-in >>'$log'; sleep 1; echo A-out >>'$log'"
a=$!
until_true "A to hold the lock" holder_is "$a"
PATH="$TMP/failps:$PATH" SHIM_FAIL="$a" spawn sh -c "echo B-in >>'$log'" 2>/dev/null
b=$!
wait "$a" "$b"
[ "$(tr '\n' ' ' <"$log")" = "A-in A-out B-in " ] || fail "a failing ps let B in: $(cat "$log")"

# A lock naming no holder is reclaimed after the grace, not before.
mkdir "$LOCK"
start=$(date +%s)
"$BASH" "$LOCK_SH" true
[ $(($(date +%s) - start)) -ge 1 ] || fail "a nameless lock was reclaimed inside its grace"

# Three waiters on one stale lock, held by a live pid that is no test-lock.sh: a ps shim answers the question about
# that pid late by arrival (arrivals FROM..FROM+2, 0.3 s apart), so with FROM=1 the later waiters judge the lock stale
# after the first has reclaimed and retaken it, and with FROM=4 every waiter has judged it stale before any reclaims.
mkdir "$TMP/bin"
cat >"$TMP/bin/ps" <<'SHIM'
#!/bin/sh
case " $* " in *" $SHIM_STALE "*) ;; *) exec /bin/ps "$@" ;; esac
n=1
until mkdir "$SHIM_DIR/arrival.$n" 2>/dev/null; do n=$((n + 1)); done
k=$((n - SHIM_FROM + 1))
if [ "$k" -ge 1 ] && [ "$k" -le 3 ]; then sleep "$(awk -v k="$k" 'BEGIN { print k * 0.3 }')"; fi
exec /bin/ps "$@"
SHIM
chmod +x "$TMP/bin/ps"
# shellcheck disable=SC2016 # $0 is the directory each waiter's sh -c is given
inside='mkdir "$0/inside" || echo OVERLAP >>"$0/runs"; echo in >>"$0/runs"; sleep 1; rmdir "$0/inside"'
for from in 1 4; do
	rm -rf "$TMP/runs" "$TMP/arrivals"
	mkdir "$TMP/arrivals" "$LOCK"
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
	kill "$stale"
	grep -q OVERLAP "$TMP/runs" && fail "FROM=$from: two waiters held the reclaimed lock at once"
	[ -z "$failed" ] || fail "FROM=$from: a waiter failed"
	[ "$(grep -c in "$TMP/runs")" = 3 ] || fail "FROM=$from: $(grep -c in "$TMP/runs") of 3 waiters ran"
	asked="$(find "$TMP/arrivals" -mindepth 1 -maxdepth 1 | wc -l | tr -d ' ')"
	[ "$asked" -ge "$((from + 2))" ] || fail "FROM=$from: the shim saw $asked questions"
	[ ! -e "$LOCK" ] || fail "FROM=$from: the lock outlived its waiters"
done

# Each signal reaches the command, and the lock is released only once it has ended, with its exit status.
for sig in TERM INT HUP QUIT; do
	spawn sh -c "trap 'kill \$s; sleep 0.3; echo $sig-ended >\"$TMP/child\"; exit 3' TERM INT HUP QUIT; echo up >'$TMP/child'; sleep 30 & s=\$!; wait"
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
	rm -f "$TMP/child"
done

# A signal during the spawn, before the fork or just after it, stops the command before it starts: a copy of
# test-lock.sh signals itself at each point, since the window is too short to hit from outside.
for at in 'spawning=1' 'child=$!'; do
	awk -v at="$at" '{ print } $0 == at { print "kill -HUP $$"; n++ } END { exit n != 1 }' "$LOCK_SH" >"$TMP/spawn-lock.sh" \
		|| fail "test-lock.sh has no line '$at' to signal at"
	for _ in 1 2 3 4 5; do
		set +e
		"$BASH" "$TMP/spawn-lock.sh" sh -c "sleep 1; touch '$TMP/spawn-ran'"
		status=$?
		set -e
		[ "$status" = 129 ] && [ ! -e "$TMP/spawn-ran" ] || fail "HUP at '$at': exit status $status, and the command ran on"
		[ ! -e "$LOCK" ] || fail "HUP at '$at' left the lock behind"
	done
done

# TERM to the holder alone reaches every process of the command, though the shell running them dies on it without
# passing it on, and the lock outlives the one that ignores it.
spawn sh -c "(trap '' TERM; sleep 1; touch '$TMP/last') & sleep 30 & echo \$! >'$TMP/orphan'; wait"
p=$!
until_true "the orphaning holder" holder_is "$p"
until_true "the orphaning command" test -s "$TMP/orphan"
kill -TERM "$p"
until_true "the holder to end long before its 30 s orphan" gone "$p"
wait "$p" || true
[ -e "$TMP/last" ] || fail "TERM released the lock before the command's last process ended"
gone "$(cat "$TMP/orphan")" || fail "TERM did not reach a process the command's shell left behind"
[ ! -e "$LOCK" ] || fail "TERM to an orphaning command left the lock behind"

# A holder killed outright (no trap runs) while its command still runs: the command's group keeps the lock past the grace,
# so B runs only after A's command ends, and a nested call from inside that command still runs straight through.
log="$TMP/killed.log"
spawn sh -c "echo \$\$ >'$TMP/a.pid'; echo A-in >>'$log'; until [ -e '$TMP/a-go' ]; do sleep 0.05; done; '$BASH' '$LOCK_SH' sh -c 'echo A-nested >>\"$log\"'; echo A-out >>'$log'"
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
sleep 1.5
grep -q B-in "$log" && fail "B ran while the killed holder's command still ran: $(cat "$log")"
touch "$TMP/a-go"
until_true "B after A's command" gone "$b"
wait "$b" || fail "B failed after the killed holder's command ended"
[ "$(tr '\n' ' ' <"$log")" = "A-in A-nested A-out B-in " ] || fail "order after a killed holder: $(cat "$log")"
[ ! -e "$LOCK" ] || fail "the lock outlived B"

# A dead holder whose recorded group is live but whose group start time went unrecorded (ps failed then) still holds:
# the waiter runs only once that group ends.
perl -e 'setpgrp(0, 0) or die "setpgrp: $!"; exec @ARGV' sleep 300 &
g=$!
orphans="$orphans $g"
mkdir "$LOCK"
dead="$(dead_pid)"
printf 'pid=%s\npstart=Thu Jan 1 00:00:00 1970\ngroup=%s\ngstart=\n' "$dead" "$g" >"$LOCK/holder.$dead"
spawn sh -c "echo ran >'$TMP/unstamped'"
p=$!
sleep 1.5
[ ! -e "$TMP/unstamped" ] || fail "a live group with no recorded start time was taken for a recycled one"
kill -- -"$g"
until_true "the waiter after the unstamped group" gone "$p"
wait "$p" || fail "the waiter failed after the unstamped group ended"
[ -e "$TMP/unstamped" ] || fail "the waiter did not run once the group ended"
[ ! -e "$LOCK" ] || fail "the lock outlived the waiter after the unstamped group"

# A lock path mkdir cannot make fails with mkdir's reason instead of spinning.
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

# A nested call under the holder runs straight through; a stale CCM_HEAVY_LOCK_HELD takes the lock as usual.
spawn sh -c "'$BASH' '$LOCK_SH' --label inner sh -c 'echo inner >\"$TMP/nested\"'"
p=$!
until_true "the nested call" gone "$p"
wait "$p" || fail "the nested call failed"
[ "$(cat "$TMP/nested")" = inner ] || fail "the nested call did not run"
CCM_HEAVY_LOCK_HELD="$(dead_pid)" "$BASH" "$LOCK_SH" sh -c "test -f '$LOCK/holder.'\$CCM_HEAVY_LOCK_HELD" \
	|| fail "a stale CCM_HEAVY_LOCK_HELD skipped the lock"

# The timed target (make perf, or its alias perf-client) runs its _perf body only through test-lock.sh, labelled
# `make perf`: against a stub lock that runs nothing, a recipe that bypasses the lock fails here or leaves a cargo marker.
fx="$TMP/make"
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
for t in test-client test-live app install test-client-live build-client-app install-client-app; do
	recipe="$(env -u MAKEFLAGS -u MFLAGS -u MAKELEVEL make -n -C "$fx" "$t" </dev/null 2>&1)" || fail "make -n $t failed: $recipe"
	case "$recipe" in
	*test-lock.sh*) fail "make $t goes through scripts/test-lock.sh; nothing in it is timed, so run its body directly" ;;
	esac
done

echo "test_lock_test: ok"
