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

# An flock on file $1 held through this shell's descriptor 9 until unlock or its exit, so a holder that dies frees it
# at once. A fixed descriptor, since macOS's /bin/bash 3.2 has no `{var}>` form; Python only takes the lock.
lock() {
  local file="$1"
  if [[ -d "$file" ]]; then rm -rf "$file"; fi
  exec 9>>"$file"
  python3 -I -c 'import fcntl, signal, sys
signal.signal(signal.SIGALRM, lambda *_: sys.exit(1))
signal.setitimer(signal.ITIMER_REAL, float(sys.argv[1]))
fcntl.flock(9, fcntl.LOCK_EX)' "${SANDBOX_LOCK_WAIT:-20}" 9>&9 || { echo "could not take the lock $file: another claim is in progress" >&2; return 1; }
}

unlock() {
  exec 9>&-
}
