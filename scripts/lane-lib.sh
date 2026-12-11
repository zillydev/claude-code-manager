# Sourced by scripts/real-claude.sh and scripts/real-agy.sh: a lane is a sandbox the user logged in once, held by one
# worktree at a time. The sourcing script sets CHECKOUT, LANE_SANDBOX, LANE_HOLDER (the claim file), LANE_LOGIN (how
# the user logs it in), LANE_APART (the paths the lane writes under), LANE_GUARDED (the real home folders those paths
# stay apart from) and log().

# shellcheck source=scripts/sandbox-lib.sh
source "$CHECKOUT/scripts/sandbox-lib.sh"

started() { ps -o lstart= -p "$1" 2>/dev/null | sed 's/^ *//'; }

# The process that claimed, still running: its pid alive with the start time recorded, so a reused pid does not count.
claimer_running() {
  local pid since
  pid="$(sed -n 2p "$LANE_HOLDER")"
  since="$(sed -n 3p "$LANE_HOLDER")"
  [[ "$pid" =~ ^[0-9]+$ && -n "$since" && "$(started "$pid")" == "$since" ]]
}

live_holder() {
  [[ -f "$LANE_HOLDER" ]] || return 1
  local holder
  holder="$(sed -n 1p "$LANE_HOLDER")"
  [[ -n "$holder" ]] || return 1
  if claimer_running; then
    printf '%s\n' "$holder"
    return 0
  fi
  return 1
}

# Refuses (exit 2) while another worktree holds a live claim.
not_held_elsewhere() {
  local holder
  if holder="$(live_holder)" && [[ "$holder" != "$CHECKOUT" ]]; then
    log "the sandbox $LANE_SANDBOX is held by $holder; it must finish (${0##*/} release there) first"
    exit 2
  fi
}

# Each path before `--`, links resolved, is neither a real home folder named after `--` (.claude, .gemini) nor inside or
# around it, for the account's home and $HOME alike, by scripts/claude-tap's notion of one directory (inode, case,
# firmlinks). Prints the first "path<TAB>~/folder" that is not, and exits 3.
apart_from_real() {
  python3 -I -c 'import importlib.machinery, importlib.util, os, sys
sys.dont_write_bytecode = True
loader = importlib.machinery.SourceFileLoader("claude_tap", sys.argv[1])
tap = importlib.util.module_from_spec(importlib.util.spec_from_loader("claude_tap", loader))
loader.exec_module(tap)
sep = sys.argv.index("--")
homes = {tap.real_home(), os.environ.get("HOME") or tap.real_home()}
for path in sys.argv[2:sep]:
    given = os.path.realpath(path)
    around = set(map(tap.identity, tap.lineage(given)))
    for name in sys.argv[sep + 1:]:
        for home in homes:
            real = os.path.realpath(os.path.join(home, name))
            if tap.identity(real) in around or tap.identity(given) in map(tap.identity, tap.lineage(real)):
                print(f"{path}\t~/{name}")
                sys.exit(3)' "$CHECKOUT/scripts/claude-tap" "$@"
}

# Refuses (exit 1) a lane whose LANE_APART paths are linked to, into or around a real LANE_GUARDED home folder, a
# dangling link too, before anything writes into the lane, deletes from it or runs its CLI on it.
sandbox_apart() {
  local hit rc=0
  hit="$(apart_from_real "${LANE_APART[@]}" -- "${LANE_GUARDED[@]}")" || rc=$?
  [[ $rc == 0 ]] && return 0
  if [[ $rc == 3 ]]; then
    log "${hit%%$'\t'*} is, is inside or contains the real ${hit#*$'\t'} (links resolved): make $LANE_SANDBOX its own directory"
  else
    log "could not check $LANE_SANDBOX against the real home folders ${LANE_GUARDED[*]}: refusing"
  fi
  exit 1
}

lane_claim() {
  local pid="$PPID" tmp
  if [[ "${1:-}" == --pid ]]; then pid="${2:?--pid needs a process id}"; fi
  sandbox_apart
  [[ -d "$LANE_SANDBOX" ]] || { log "no sandbox at $LANE_SANDBOX: the user logs it in once ($LANE_LOGIN)"; exit 1; }
  lock "$LANE_HOLDER.lock"
  not_held_elsewhere
  if [[ -f "$LANE_HOLDER" && "$(sed -n 1p "$LANE_HOLDER")" != "$CHECKOUT" ]]; then
    log "taking over a stale claim by $(sed -n 1p "$LANE_HOLDER")"
  fi
  tmp="$LANE_HOLDER.$$.tmp"
  printf '%s\n%s\n%s\n' "$CHECKOUT" "$pid" "$(started "$pid")" >"$tmp"
  mv "$tmp" "$LANE_HOLDER"
  unlock "$LANE_HOLDER.lock"
}

# --idle: only while the process that claimed is gone, so a recording in this worktree keeps its claim.
lane_release() {
  [[ -f "$LANE_HOLDER" ]] || return 0
  if [[ "$(sed -n 1p "$LANE_HOLDER")" != "$CHECKOUT" ]]; then
    log "not released: held by $(sed -n 1p "$LANE_HOLDER")"
    return 0
  fi
  if [[ "${1:-}" == --idle ]] && claimer_running && [[ "$(sed -n 2p "$LANE_HOLDER")" != "$PPID" ]]; then
    return 0
  fi
  rm -f "$LANE_HOLDER"
  log "released"
}

lane_holder() {
  local holder
  if holder="$(live_holder)"; then echo "$holder"
  elif [[ -f "$LANE_HOLDER" ]]; then echo "free (stale claim by $(sed -n 1p "$LANE_HOLDER"))"
  else echo "free"; fi
}
