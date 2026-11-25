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

# mkdir is atomic: one caller at a time holds $1 until unlock or its exit. The holder's pid is kept inside, so a
# lock whose holder died is broken at once; one with no pid yet is a holder between mkdir and writing it.
lock() {
  local dir="$1" tries=0 pid
  until mkdir "$dir" 2>/dev/null; do
    pid="$(cat "$dir/pid" 2>/dev/null || true)"
    if [[ "$pid" =~ ^[0-9]+$ ]] && ! kill -0 "$pid" 2>/dev/null; then rm -rf "$dir"; continue; fi
    if ((++tries > 200)); then
      echo "could not take the lock $dir (held by ${pid:-a process starting})" >&2
      return 1
    fi
    sleep 0.05
  done
  echo "$$" >"$dir/pid"
  # shellcheck disable=SC2064
  trap "rm -rf '$dir'" EXIT
}

unlock() {
  rm -rf "$1"
  trap - EXIT
}
