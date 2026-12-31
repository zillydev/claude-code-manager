# scripts/lock-lib.sh: sourced by test-lock.sh (this Mac's one heavy-test lock) and work-slot.sh (its work slots), which
# set NAME, LOCK, POLL_S and GRACE_S; bash 3.2.
#
# A lock is the directory $LOCK, made with an atomic mkdir; inside it, holder.<pid> names the shell holding it (pid, its
# ps start time, checkout, label, start) and, before CMD starts, CMD's process group (group, gstart). A holder whose pid
# is gone (or was recycled) while its group has no process left, or a lock that names no holder for GRACE_S, is
# reclaimed; a holder killed outright (SIGKILL) keeps the lock until the last process of CMD ends. Reclaiming and
# releasing both remove the lock under its reap mutex, so the lock a reaper judges is the one it removes, never one taken
# since. The mutex is a flock on the lock dir itself: the kernel keeps it for its owner however long that stalls and
# frees it the moment the owner dies.

# How often the waiting message repeats while the same holders keep the lock.
NOTE_EVERY_S=60
# LOCK [wait]: takes the reap mutex on fd 9, which the shell keeps open past perl's exit, waiting for it only when told to;
# fails when the dir fd 9 opened is no longer the one at LOCK, since a mutex on a removed dir guards nothing.
# shellcheck disable=SC2016 # perl's own variables
REAP_MUTEX='use Fcntl ":flock"; open my $dir, "<&=", 9 or exit 1; flock $dir, LOCK_EX | ($ARGV[1] ? 0 : LOCK_NB) or exit 1;
	my @held = stat $dir; my @now = stat $ARGV[0]; exit !(@held && @now && "@held[0, 1]" eq "@now[0, 1]")'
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
interrupted=""
# A HUP, INT, QUIT or TERM before CMD is spawned releases the lock and exits 128+n; one during the spawn is held until
# CMD's subshell reports in, which then exits 128+n without starting CMD; from then on each goes to CMD's whole process
# group, waited out before the release.
on_signal() {
	if [ -n "$forwarding" ]; then
		signalled=1
		interrupted=1
		kill -"$1" -- -"$child" 2>/dev/null
	elif [ -n "$spawning" ]; then
		pending="$1"
	else
		exit $((128 + $(kill -l "$1")))
	fi
}
release() {
	if [ -n "$acquired" ] && { exec 9<"$LOCK"; } 2>/dev/null; then
		# Without perl the lock is still removed: one left behind would only wait to be reaped.
		perl -e "$REAP_MUTEX" "$LOCK" wait
		[ ! -f "$LOCK/holder.$$" ] || rm -rf "$LOCK"
		exec 9<&-
	fi
	acquired=""
}

# Reclaims the stale lock when, holding its reap mutex, this waiter still judges it stale; fails when another waiter is
# reaping it or it is no longer stale.
reclaim() {
	local status=1
	{ exec 9<"$LOCK"; } 2>/dev/null || return 1
	if perl -e "$REAP_MUTEX" "$LOCK" && stale; then
		rm -rf "$LOCK"
		status=0
	fi
	exec 9<&-
	return "$status"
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
	local status spawned="$LOCK/spawned.$$" verdict="$LOCK/verdict.$$"
	# CMD is its own background process group, so a signal here is handled at once and forwarded to all of it (a make
	# recipe shell dies on TERM without passing it on); that group would stop on SIGTTIN reading a terminal stdin.
	[ ! -t 0 ] || exec </dev/null
	spawning=1
	# bash's fresh subshell swallows a signal that lands before its `trap -`, so none is forwarded until it reports in on
	# fd 9; fd 8 then says `go`, or names a signal that came meanwhile, since one sent while it execs CMD can be lost.
	if ! { mkfifo "$spawned" "$verdict" && exec 9<>"$spawned" 8<>"$verdict"; }; then
		echo "$NAME: cannot make the spawn pipes in $LOCK" >&2
		exit 1
	fi
	# Each side then keeps only its own end, so either one's death ends the other's read; a `read -t` that expires
	# mid-line would drop what it had read.
	set -m
	(
		trap - HUP INT QUIT TERM
		{ exec 9>"$spawned" 8<"$verdict"; } 2>/dev/null || exit 1
		echo >&9
		read -r word <&8 || exit 1
		[ "$word" = go ] || exit $((128 + $(kill -l "$word")))
		exec "${CMD[@]}" 8<&- 9>&-
	) &
	child=$!
	set +m
	exec 9<"$spawned"
	until read -r -u 9 _; do kill -0 "$child" 2>/dev/null || break; done
	exec 9<&-
	rm -f "$spawned" "$verdict"
	# Recorded before `go`, so CMD never runs in a group no waiter knows of.
	{
		cat "$LOCK/holder.$$"
		echo "group=$child"
		echo "gstart=$(pstart "$child")"
	} >"$LOCK/.holder.$$" && mv "$LOCK/.holder.$$" "$LOCK/holder.$$"
	echo "${pending:-go}" >&8
	exec 8>&-
	forwarding=1
	[ -z "$pending" ] || on_signal "$pending"
	# A wait a trap cut short returns 128+n even when CMD has ended by then; bash keeps CMD's status for the next wait.
	while :; do
		interrupted=""
		wait "$child"
		status=$?
		[ -n "$interrupted" ] || kill -0 "$child" 2>/dev/null || break
	done
	# After a signal, the group's processes the dead leader orphaned still hold the cores until they end.
	if [ -n "$signalled" ]; then
		while kill -0 -- -"$child" 2>/dev/null; do sleep "$POLL_S"; done
	fi
	release
	exit "$status"
}
