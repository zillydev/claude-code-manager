# Sourced by scripts/guided.sh and scripts/real-claude.sh: a sandbox's own `claude`, its login, and a lock.

# `claude` on the config dir $1, with none of the launching session's CLAUDE* variables.
sandbox_claude() {
  local dir="$1" scrub=() v
  shift
  for v in $(compgen -e); do
    if [[ "$v" == CLAUDE* ]]; then scrub+=(-u "$v"); fi
  done
  env "${scrub[@]+"${scrub[@]}"}" CLAUDE_CONFIG_DIR="$dir" claude "$@"
}

# Reads only `loggedIn`: the rest of `auth status` names the account and is never printed.
logged_in() {
  local out
  out="$(sandbox_claude "$1" auth status 2>/dev/null)" || true
  python3 -I -c 'import json, sys; sys.exit(0 if json.loads(sys.argv[1] or "{}").get("loggedIn") is True else 1)' \
    "$out" 2>/dev/null
}

# An flock on file $1 held through this shell's own descriptor until unlock or its exit, so a holder that dies frees
# it at once. Python only takes it: the lock belongs to the open file both share.
lock() {
  local file="$1"
  if [[ -d "$file" ]]; then rm -rf "$file"; fi
  exec {LOCK_FD}>>"$file"
  python3 -I -c 'import fcntl, sys, time
for _ in range(int(float(sys.argv[2]) / 0.05)):
    try:
        fcntl.flock(int(sys.argv[1]), fcntl.LOCK_EX | fcntl.LOCK_NB)
        sys.exit(0)
    except BlockingIOError:
        time.sleep(0.05)
sys.exit(1)' "$LOCK_FD" "${SANDBOX_LOCK_WAIT:-20}" || { echo "could not take the lock $file: another claim is in progress" >&2; return 1; }
}

unlock() {
  exec {LOCK_FD}>&-
}
