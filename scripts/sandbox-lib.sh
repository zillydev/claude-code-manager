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

# mkdir is atomic: one caller at a time holds $1 until unlock or its exit. A lock older than a minute
# outlived the process that took it.
lock() {
  local dir="$1" tries=0
  until mkdir "$dir" 2>/dev/null; do
    if [[ -n "$(find "$dir" -maxdepth 0 -mmin +1 2>/dev/null)" ]]; then rmdir "$dir" 2>/dev/null || true; fi
    if ((++tries > 200)); then
      echo "could not take the lock $dir" >&2
      return 1
    fi
    sleep 0.05
  done
  # shellcheck disable=SC2064
  trap "rmdir '$dir' 2>/dev/null || true" EXIT
}

unlock() {
  rmdir "$1" 2>/dev/null || true
  trap - EXIT
}
