# Sourced by scripts/real-claude.sh and scripts/real-agy.sh: a lane is a sandbox the user logged in once, held by one
# worktree at a time. The sourcing script sets CHECKOUT, LANE_SANDBOX, LANE_HOLDER (the claim file), LANE_MARK (the
# file in an agent copy's state dir naming the sandbox it runs on), LANE_LOGIN (how the user logs it in) and log().

# shellcheck source=scripts/sandbox-lib.sh
source "$CHECKOUT/scripts/sandbox-lib.sh"

# Whether the agent copy of `checkout` runs on this lane: its pid (scripts/agent-app.sh's state dir) is alive and its
# recorded sandbox is this one.
copy_running() {
  local state
  state="/tmp/ccm-agent-$(printf %s "$1" | shasum | cut -c1-8)"
  [[ -f "$state/app.pid" ]] && kill -0 "$(cat "$state/app.pid")" 2>/dev/null &&
    [[ -f "$state/$LANE_MARK" && "$(cat "$state/$LANE_MARK")" == "$LANE_SANDBOX" ]]
}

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
  if copy_running "$holder" || claimer_running; then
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

lane_claim() {
  local pid="$PPID" tmp
  if [[ "${1:-}" == --pid ]]; then pid="${2:?--pid needs a process id}"; fi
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
