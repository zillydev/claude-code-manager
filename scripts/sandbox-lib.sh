# Sourced by scripts/guided.sh, scripts/real-claude.sh and scripts/agent-app.sh: a sandbox's own `claude`, its login,
# a lock, and a window's own WebKit data store.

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

# WebKit keeps a named data store (CM_DATA_STORE, src/agent_bridge.rs) under the executable's name: a window's
# localStorage and IndexedDB.
WEB_STORES="$HOME/Library/WebKit/claude-code-manager-app/WebsiteDataStore"

# Prints the data store that file $1 names, naming a new one when it holds none. With --new, always a new one, and
# the old one's directory goes, so nothing written under it is read again; only a UUID is ever removed.
web_store() {
  local id
  id="$(cat "$1" 2>/dev/null || true)"
  if [[ "$id" =~ ^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$ ]]; then
    [[ "${2:-}" == --new ]] || { printf '%s\n' "$id"; return 0; }
    rm -rf "${WEB_STORES:?}/$id"
  fi
  id="$(uuidgen | tr '[:upper:]' '[:lower:]')"
  # Renamed into place: a file cut short would name no store.
  printf '%s\n' "$id" >"$1.tmp" && mv "$1.tmp" "$1"
  printf '%s\n' "$id"
}
