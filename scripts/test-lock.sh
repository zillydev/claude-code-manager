#!/usr/bin/env bash
# scripts/test-lock.sh [--label NAME] CMD...: runs CMD holding this Mac's one heavy-test lock, so two checkouts'
# suites never share the cores and push each other's timing gates over budget; a second caller waits its turn.
#
# The lock is the directory $CCM_HEAVY_LOCK (default /tmp/ccm-heavy-test.lock), made with an atomic
# mkdir; inside it, holder.<pid> names the shell holding it (pid, its ps start time, checkout, label, start) and, before
# CMD starts, CMD's process group (group, gstart). A holder whose pid is gone (or was recycled) while its group has no
# process left, or a lock that names no holder for GRACE_S, is reclaimed under the lock's reap mutex (mkdir <lock>/reap),
# so two waiters never both reclaim it and a lock taken in between is never removed; a holder killed outright (SIGKILL)
# keeps the lock until the last process of CMD ends. Under CCM_HEAVY_LOCK_HELD=<the holder's pid> (exported to CMD) a
# nested call from a live holder, or from inside its group, runs straight through.
set -u

# A non-interactive shell's background job starts with INT and QUIT ignored, and no shell can trap a signal ignored on
# entry (under bash 3.2 not even after its subshell's `trap -`), so this restarts once, in its own bash, with both reset.
if [ -z "${CCM_HEAVY_LOCK_SIGDFL:-}" ]; then
	CCM_HEAVY_LOCK_SIGDFL=1 exec perl -e '$SIG{INT} = $SIG{QUIT} = "DEFAULT"; exec @ARGV or die "test-lock: $ARGV[0]: $!\n"' \
		"$BASH" "$0" "$@"
fi
unset CCM_HEAVY_LOCK_SIGDFL

LOCK="${CCM_HEAVY_LOCK:-/tmp/ccm-heavy-test.lock}"
# The poll interval is the requirement here: a waiter checks the holder this often.
POLL_S="${CCM_HEAVY_LOCK_POLL_S:-2}"
# The spawn handshake's `read -t` bound: bash 3.2 takes whole seconds only, so POLL_S rounded up, at least 1. A read
# returns as soon as its line comes; the bound only paces the check that the other side is alive.
READ_S="${POLL_S%%.*}"
case "$POLL_S" in *.*[1-9]*) READ_S=$((${READ_S:-0} + 1)) ;; esac
[ "${READ_S:-0}" -ge 1 ] || READ_S=1
# How often the waiting message repeats while the same holder keeps the lock.
NOTE_EVERY_S=60
# A lock dir with no readable holder file this long (a holder killed between mkdir and its write) is stale.
GRACE_S="${CCM_HEAVY_LOCK_GRACE_S:-10}"
# A reap mutex this old belongs to a reaper that died mid-reap (a reap takes milliseconds).
REAP_STALE_S=30

label=""
if [ "${1:-}" = "--label" ]; then
	[ $# -ge 2 ] || { echo "usage: $0 [--label NAME] CMD..." >&2; exit 2; }
	label="$2"
	shift 2
fi
[ $# -ge 1 ] || { echo "usage: $0 [--label NAME] CMD..." >&2; exit 2; }
[ -n "$label" ] || label="$*"

pstart() { LC_ALL=C ps -o lstart= -p "$1" 2>/dev/null | tr -s ' '; }
# pid holder-file: whether pid is still the holder that file names. A recycled pid (this waiter's own included) started
# at another time; a failing ps proves nothing, so a pid kill -0 finds counts as alive.
alive() {
	[ "$1" != "$$" ] && kill -0 "$1" 2>/dev/null || return 1
	local now
	now="$(pstart "$1")"
	[ -z "$now" ] || [ "$now" = "$(field pstart "$2")" ]
}
inode() { stat -f %i "$1" 2>/dev/null || stat -c %i "$1" 2>/dev/null; }
mtime() { stat -f %m "$1" 2>/dev/null || stat -c %Y "$1" 2>/dev/null; }
# The lock's holder file and its pid, or empty when it names none (or several, which only a corrupt lock does).
holder_file() {
	local f found=""
	for f in "$LOCK"/holder.*; do
		[ -f "$f" ] || continue
		[ -z "$found" ] || return 0
		found="$f"
	done
	case "${found##*/holder.}" in '' | *[!0-9]*) return 0 ;; esac
	printf '%s\n' "$found"
}
field() { sed -n "s/^$1=//p" "$2" 2>/dev/null | head -1; }
# holder-file: whether the command group it records still has a process. A leader still alive with another start time
# is a recycled pid leading a group of its own; a dead leader's pid is never reused while its group has members. With
# either start time unknown (ps failed), a live group counts as held.
group_alive() {
	local g now was
	g="$(field group "$1")"
	[ -n "$g" ] && kill -0 -- -"$g" 2>/dev/null || return 1
	now="$(pstart "$g")"
	was="$(field gstart "$1")"
	[ -z "$now" ] || [ -z "$was" ] || [ "$now" = "$was" ]
}

held="${CCM_HEAVY_LOCK_HELD:-}"
if [ -n "$held" ] && [ -f "$LOCK/holder.$held" ]; then
	if alive "$held" "$LOCK/holder.$held" ||
		[ "$(ps -o pgid= -p $$ 2>/dev/null | tr -d ' ')" = "$(field group "$LOCK/holder.$held")" ]; then
		exec "$@"
	fi
fi

me=""
for _ in 1 2 3; do
	me="$(pstart $$)"
	[ -z "$me" ] || break
	sleep "$POLL_S"
done
[ -n "$me" ] || { echo "test-lock: ps cannot read this shell's start time, which names it as the holder" >&2; exit 1; }

acquired=""
child=""
spawning=""
forwarding=""
pending=""
signalled=""
# A HUP, INT, QUIT or TERM before CMD is spawned releases the lock and exits 128+n; one during the spawn is held until
# CMD's subshell reports in, which then exits 128+n without starting CMD; from then on each goes to CMD's whole process
# group, waited out before the release.
on_signal() {
	if [ -n "$forwarding" ]; then
		signalled=1
		kill -"$1" -- -"$child" 2>/dev/null
	elif [ -n "$spawning" ]; then
		pending="$1"
	else
		exit $((128 + $(kill -l "$1")))
	fi
}
release() {
	if [ -n "$acquired" ] && [ -f "$LOCK/holder.$$" ]; then
		rm -rf "$LOCK"
	fi
	acquired=""
}

# Reclaims the stale lock when, holding its reap mutex, this waiter still judges it stale (a dir retaken since names a
# live holder, or is a new inode); fails when another waiter is reaping it or it is no longer stale.
reclaim() {
	local m
	if ! mkdir "$LOCK/reap" 2>/dev/null; then
		m="$(mtime "$LOCK/reap")"
		# A dead reaper's mutex: renaming it is the exclusive claim on clearing it.
		if [ -n "$m" ] && [ $(($(date +%s) - m)) -ge "$REAP_STALE_S" ] && mv "$LOCK/reap" "$LOCK/reap.dead.$$" 2>/dev/null; then
			rm -rf "$LOCK/reap.dead.$$"
		fi
		return 1
	fi
	if stale; then
		rm -rf "$LOCK"
		return 0
	fi
	rmdir "$LOCK/reap" 2>/dev/null
	return 1
}

nameless_inode=""
nameless_since=0
# Whether the current lock dir is stale: its holder and the command group it records are dead, or it has named none for
# GRACE_S.
stale() {
	local f
	f="$(holder_file)"
	if [ -n "$f" ]; then
		nameless_inode=""
		alive "${f##*/holder.}" "$f" && return 1
		group_alive "$f" && return 1
		return 0
	fi
	local now ino
	now="$(date +%s)"
	ino="$(inode "$LOCK")"
	[ -n "$ino" ] || return 1
	if [ "$ino" != "$nameless_inode" ]; then
		nameless_inode="$ino"
		nameless_since="$now"
	fi
	[ $((now - nameless_since)) -ge "$GRACE_S" ]
}

noted=""
noted_at=0
misses=0
while :; do
	if err="$(mkdir "$LOCK" 2>&1)"; then
		acquired=1
		trap release EXIT
		for sig in HUP INT QUIT TERM; do
			# shellcheck disable=SC2064 # each trap names its own signal
			trap "on_signal $sig" "$sig"
		done
		{
			echo "pid=$$"
			echo "pstart=$me"
			echo "checkout=$(pwd -P)"
			echo "target=$label"
			echo "started=$(date '+%Y-%m-%d %H:%M:%S')"
		} >"$LOCK/.holder.$$"
		mv "$LOCK/.holder.$$" "$LOCK/holder.$$"
		break
	fi
	if [ ! -e "$LOCK" ]; then
		# A lock released between the mkdir and this check is retried at once; a path mkdir cannot make at all fails.
		misses=$((misses + 1))
		[ "$misses" -lt 3 ] || { echo "test-lock: cannot make the lock: $err" >&2; exit 1; }
		continue
	fi
	misses=0
	if stale && reclaim; then
		continue
	fi
	f="$(holder_file)"
	if [ -n "$f" ]; then
		now="$(date +%s)"
		if [ "$f" != "$noted" ] || [ $((now - noted_at)) -ge "$NOTE_EVERY_S" ]; then
			echo "waiting for the heavy-test lock held by pid ${f##*/holder.} (checkout $(field checkout "$f"), $(field target "$f")) since $(field started "$f")" >&2
			noted="$f"
			noted_at="$now"
		fi
	fi
	sleep "$POLL_S"
done

export CCM_HEAVY_LOCK_HELD=$$
# CMD is its own background process group, so a signal here is handled at once and forwarded to all of it (a make
# recipe shell dies on TERM without passing it on); that group would stop on SIGTTIN reading a terminal stdin.
[ ! -t 0 ] || exec </dev/null
spawning=1
# bash's fresh subshell swallows a signal that lands before its `trap -`, so nothing is forwarded until it has reported
# in on fd 9 (or died). It then waits on fd 8 for `go`, or for the name of a signal that came during the spawn, which it
# exits on: one forwarded while it execs CMD can be lost (seen under fork-heavy load), so the spawn's own never is. Both
# pipes are closed again before CMD starts. The holder file records the group before `go`, so CMD never runs unrecorded;
# a subshell whose holder dies before `go` ($$ is the holder's pid there) exits instead of holding the lock forever.
if ! { mkfifo "$LOCK/spawned" "$LOCK/verdict" && exec 9<>"$LOCK/spawned" 8<>"$LOCK/verdict" && rm "$LOCK/spawned" "$LOCK/verdict"; }; then
	echo "test-lock: cannot make the spawn pipes in $LOCK" >&2
	exit 1
fi
set -m
(
	trap - HUP INT QUIT TERM
	echo >&9
	until read -r -t "$READ_S" verdict <&8; do kill -0 $$ 2>/dev/null || exit 1; done
	[ "$verdict" = go ] || exit $((128 + $(kill -l "$verdict")))
	exec "$@" 8>&- 9>&-
) &
child=$!
set +m
until read -r -t "$READ_S" -u 9 _; do kill -0 "$child" 2>/dev/null || break; done
exec 9>&-
{
	cat "$LOCK/holder.$$"
	echo "group=$child"
	echo "gstart=$(pstart "$child")"
} >"$LOCK/.holder.$$" && mv "$LOCK/.holder.$$" "$LOCK/holder.$$"
echo "${pending:-go}" >&8
exec 8>&-
forwarding=1
[ -z "$pending" ] || on_signal "$pending"
while :; do
	wait "$child"
	status=$?
	kill -0 "$child" 2>/dev/null || break
done
# After a signal, the group's processes the dead leader orphaned still hold the cores until they end.
if [ -n "$signalled" ]; then
	while kill -0 -- -"$child" 2>/dev/null; do sleep "$POLL_S"; done
fi
release
exit "$status"
