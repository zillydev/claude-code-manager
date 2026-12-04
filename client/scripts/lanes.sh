# shellcheck shell=bash
# Sourced by client/scripts/real-lane-tests.sh and live-tests.sh: what every run on the agents' lanes
# (scripts/real-claude.sh, scripts/real-agy.sh) does around its tests. The sourcing script defines say() and may set
# LANES_SCRIPTS (default: the repo's scripts/) to stand-in lane scripts. Safe under `set -euo pipefail`.

LANES_SCRIPTS="${LANES_SCRIPTS:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../../scripts" && pwd)}"
LANES_CLAUDE="$LANES_SCRIPTS/real-claude.sh"
LANES_AGY="$LANES_SCRIPTS/real-agy.sh"

# Nothing inherited may sign a CLI in another way or point it at another store: the lanes' own login and home only.
# ccm_core::real::lanes::REFUSED_PREFIXES refuses the same prefixes in-process, and its
# lanes_sh_scrubs_exactly_the_refused_prefixes test pins this regex to that list.
lanes_scrub_env() {
  local v
  for v in $(compgen -e); do
    if [[ "$v" =~ ^(AGY_|GEMINI_|ANTIGRAVITY_|CLAUDE|CCM_AGY_|ANTHROPIC_|GOOGLE_) ]]; then unset "$v"; fi
  done
}

# Exit 2 naming the one-time login, which only the user runs, when a lane is signed out.
lanes_require_login() {
  local cli status
  for cli in claude agy; do
    command -v "$cli" >/dev/null || { say "no $cli on PATH"; exit 1; }
  done
  status="$("$LANES_CLAUDE" status)"
  if ! grep -qx 'login=yes' <<<"$status"; then
    say "the claude lane is not logged in; log it in once: CLAUDE_CONFIG_DIR=$("$LANES_CLAUDE" path) claude auth login"
    exit 2
  fi
  status="$("$LANES_AGY" status)"
  if ! grep -qx 'login=yes' <<<"$status"; then
    say "the agy lane is not signed in; sign it in once, in your own terminal: $LANES_SCRIPTS/real-agy.sh login"
    exit 2
  fi
}

# The claim file a lane script keeps beside its lane (checkout, pid, start time): `holder` for claude, `agy-holder` for agy.
lanes_holder_file() {
  local lane
  if [[ "$1" == claude ]]; then
    lane="$("$LANES_CLAUDE" path)"
    printf '%s\n' "${lane%/*}/holder"
  else
    lane="$("$LANES_AGY" path)"
    printf '%s\n' "${lane%/*}/agy-holder"
  fi
}

# Claims both lanes for PID. Exit 2 while either is held live (its claimer running, or an agent copy on it) for any
# other pid, this checkout's included: the lane script would take that claim over and the other run lose its lane.
lanes_claim() {
  local pid="${1:?lanes_claim needs a pid}" cli script held file
  for cli in claude agy; do
    if [[ "$cli" == claude ]]; then script="$LANES_CLAUDE"; else script="$LANES_AGY"; fi
    held="$("$script" holder)"
    file="$(lanes_holder_file "$cli")"
    if [[ "$held" != free* && ! ( -f "$file" && "$(sed -n 2p "$file")" == "$pid" ) ]]; then
      say "the $cli lane is held by $held for pid $(sed -n 2p "$file" 2>/dev/null); let it finish (${script##*/} release there) first"
      exit 2
    fi
  done
  # Set first, so a release after the agy claim fails still gives back the claude lane.
  LANES_CLAIMED="$pid"
  "$LANES_CLAUDE" claim --pid "$pid"
  "$LANES_AGY" claim --pid "$pid"
}

# Gives back each lane whose claim still names the pid lanes_claim claimed for; a claim another run took since stays.
lanes_release() {
  local cli script file
  [[ -n "${LANES_CLAIMED:-}" ]] || return 0
  for cli in claude agy; do
    if [[ "$cli" == claude ]]; then script="$LANES_CLAUDE"; else script="$LANES_AGY"; fi
    file="$(lanes_holder_file "$cli" 2>/dev/null)" || continue
    if [[ -f "$file" && "$(sed -n 2p "$file")" == "$LANES_CLAIMED" ]]; then "$script" release >/dev/null 2>&1 || true; fi
  done
}

# Both CLIs' versions, asked under the lanes so not even a version check reads or writes the user's ~/.claude or ~/.gemini.
lanes_versions() {
  say "claude $(CLAUDE_CONFIG_DIR="$("$LANES_CLAUDE" path)" claude --version 2>/dev/null | head -1)"
  say "agy $(HOME="$("$LANES_AGY" path)" agy --version 2>/dev/null | head -1)"
}

# Every process group RUN/groups names that still has a member, and every process naming a session in RUN/sessions.
lanes_leaks() {
  local run="${1:?lanes_leaks needs the run folder}" pgid id
  if [[ -f "$run/groups" ]]; then
    while read -r pgid; do
      if [[ -n "$pgid" ]] && kill -0 -- "-$pgid" 2>/dev/null; then echo "group $pgid: $(pgrep -g "$pgid" | tr '\n' ' ')"; fi
    done <"$run/groups"
  fi
  if [[ -f "$run/sessions" ]]; then
    while read -r id; do
      [[ -n "$id" ]] && pgrep -lf "$id" || true
    done <"$run/sessions"
  fi
}
