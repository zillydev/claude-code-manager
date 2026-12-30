# scripts/lock-lib.sh: sourced by test-lock.sh (this Mac's one heavy-test lock) and work-slot.sh (its work slots), which
# set NAME, LOCK, POLL_S and GRACE_S; bash 3.2.
#
# A lock is the directory $LOCK, made with an atomic mkdir; inside it, holder.<pid> names the shell holding it (pid, its
# ps start time, checkout, label, start) and, before CMD starts, CMD's process group (group, gstart). A holder whose pid
# is gone (or was recycled) while its group has no process left, or a lock that names no holder for GRACE_S, is
# reclaimed under the lock's reap mutex (mkdir <lock>/reap), so two waiters never both reclaim it and a lock taken in
# between is never removed; a holder killed outright (SIGKILL) keeps the lock until the last process of CMD ends.

# How often the waiting message repeats while the same holders keep the lock.
NOTE_EVERY_S=60
# A reap mutex this old belongs to a reaper that died mid-reap (a reap takes milliseconds).
REAP_STALE_S=30
# Which of several locks $LOCK is now; each has its own nameless grace.
SLOT=0

# A non-interactive shell's background job starts with INT and QUIT ignored, and no shell can trap a signal ignored on
# entry (under bash 3.2 not even after its subshell's `trap -`), so this restarts $0 once, in its own bash, with both reset.
lock_sigdfl() {
	if [ -z "${CCM_LOCK_SIGDFL:-}" ]; then
		CCM_LOCK_SIGDFL=1 exec perl -e '$SIG{INT} = $SIG{QUIT} = "DEFAULT"; exec @ARGV or die "$ARGV[1]: $ARGV[0]: $!\n"' \
			"$BASH" "$0" "$@"
	fi
	unset CCM_LOCK_SIGDFL
}

# [--label NAME] CMD...: sets label and CMD.
lock_args() {
	label=""
	if [ "${1:-}" = "--label" ]; then
		[ $# -ge 2 ] || { echo "usage: $0 [--label NAME] CMD..." >&2; exit 2; }
		label="$2"
		shift 2
	fi
	[ $# -ge 1 ] || { echo "usage: $0 [--label NAME] CMD..." >&2; exit 2; }
	[ -n "$label" ] || label="$*"
	CMD=("$@")
}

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
holder_desc() { echo "pid ${1##*/holder.} (checkout $(field checkout "$1"), $(field target "$1")) since $(field started "$1")"; }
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

# pid holder-file: whether this call runs under that holder: it is alive, or this shell is in its command's group.
nested_in() {
	[ -n "$1" ] && [ -f "$2" ] || return 1
	alive "$1" "$2" || [ "$(ps -o pgid= -p $$ 2>/dev/null | tr -d ' ')" = "$(field group "$2")" ]
}

# Sets me, this shell's start time.
lock_identity() {
	me=""
	for _ in 1 2 3; do
		me="$(pstart $$)"
		[ -z "$me" ] || return 0
		sleep "$POLL_S"
	done
	echo "$NAME: ps cannot read this shell's start time, which names it as the holder" >&2
	exit 1
}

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

nameless_inode=()
nameless_since=()
# Whether the current lock dir is stale: its holder and the command group it records are dead, or it has named none for
# GRACE_S.
stale() {
	local f
	f="$(holder_file)"
	if [ -n "$f" ]; then
		nameless_inode[SLOT]=""
		alive "${f##*/holder.}" "$f" && return 1
		group_alive "$f" && return 1
		return 0
	fi
	local now ino
	now="$(date +%s)"
	ino="$(inode "$LOCK")"
	[ -n "$ino" ] || return 1
	if [ "$ino" != "${nameless_inode[SLOT]:-}" ]; then
		nameless_inode[SLOT]="$ino"
		nameless_since[SLOT]="$now"
	fi
	[ $((now - nameless_since[SLOT])) -ge "$GRACE_S" ]
}

# Takes $LOCK, reclaiming it first when stale; fails while another holds it.
acquire() {
	local err sig misses=0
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
			return 0
		fi
		if [ ! -e "$LOCK" ]; then
			# A lock released between the mkdir and this check is retried at once; a path mkdir cannot make at all fails.
			misses=$((misses + 1))
			[ "$misses" -lt 3 ] || { echo "$NAME: cannot make the lock: $err" >&2; exit 1; }
			continue
		fi
		misses=0
		stale && reclaim || return 1
	done
}

noted=""
noted_at=0
# HOLDERS MESSAGE: prints the waiting message when the holders changed, and every NOTE_EVERY_S while they stay.
note() {
	local now
	now="$(date +%s)"
	if [ "$1" != "$noted" ] || [ $((now - noted_at)) -ge "$NOTE_EVERY_S" ]; then
		echo "$2" >&2
		noted="$1"
		noted_at="$now"
	fi
}

# Runs CMD under the lock acquire took and exits with its status.
run_held() {
	# The spawn handshake's `read -t` bound: bash 3.2 takes whole seconds only, so POLL_S rounded up, at least 1. A read
	# returns as soon as its line comes; the bound only paces the check that the other side is alive.
	local status read_s="${POLL_S%%.*}"
	case "$POLL_S" in *.*[1-9]*) read_s=$((${read_s:-0} + 1)) ;; esac
	[ "${read_s:-0}" -ge 1 ] || read_s=1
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
		echo "$NAME: cannot make the spawn pipes in $LOCK" >&2
		exit 1
	fi
	set -m
	(
		trap - HUP INT QUIT TERM
		echo >&9
		until read -r -t "$read_s" verdict <&8; do kill -0 $$ 2>/dev/null || exit 1; done
		[ "$verdict" = go ] || exit $((128 + $(kill -l "$verdict")))
		exec "${CMD[@]}" 8>&- 9>&-
	) &
	child=$!
	set +m
	until read -r -t "$read_s" -u 9 _; do kill -0 "$child" 2>/dev/null || break; done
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
}
