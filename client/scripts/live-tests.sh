#!/usr/bin/env bash
# client/scripts/live-tests.sh --budget S [TEST NAME FILTER...] (`make test-client-live`): every live test against the
# installed claude, agy, codex and opencode, three trees at once: ccm-core's integration tests (RealBackend) on the first three and
# on opencode, and ccm-app's live walks (the binary, through app-tests.sh; default filter live::). Every test makes its own
# sandbox (crates/ccm-core/tests/shared/live_sandbox.rs); this script only hands down the sign-ins: ~/.claude-code-oauth-token as
# CLAUDE_CODE_OAUTH_TOKEN, the signed-in agy home's .gemini (scripts/real-agy.sh) as CCM_LIVE_AGY_AUTH, whose auth
# files each sandbox copies, and a copy of ~/.codex/auth.json in the run's folder with an empty refresh token
# (kb agents/codex-sandbox-home-auth.md) as CCM_LIVE_CODEX_AUTH; with no codex or no Codex sign-in the Codex tests say
# why and skip. OpenCode's run on a scripted model and need no sign-in: they skip when ccm finds no opencode, and the one on a
# real model without a key in CCM_LIVE_OPENCODE_KEY. No sign-in is used up by a copy (Google keeps agy's refresh token,
# Codex's copy holds none), so the tests run in parallel and no run waits on another checkout's. The temp dir is this
# user's own (getconf DARWIN_USER_TEMP_DIR), never an inherited TMPDIR, and exits 2 if it lies in ~/Library, ~/.claude,
# ~/.gemini, ~/.codex or <config>/claude-code-manager.
# It exits 2 naming the one-time sign-in when either is missing. Every live test prints `ccm-live-test: ran|skipped
# <provider> <name>` (ccm-core/tests/shared/live_sandbox.rs `tally`), and the run reports each provider's run and skipped
# counts and the OpenCode it ran; it fails when either of the trees that sign in passed no test, an integration test
# passed without that line, a provider ran no test that the run targets (Claude and agy always, Codex when signed in,
# OpenCode unless its tests say that there is none, with a filter only those it names), the largest
# cargo `finished in` is at least S seconds or a tree still runs 2×S seconds after it started (all are then ended), its
# queueing for a GPU slot behind other checkouts' runs counted in neither (live-queue.sh), or a process group a test ran, a
# process naming a test's session or one with a file of the run open outlives the run.
# Each tree runs in a process group of its own, which a deadline, an INT or a TERM ends (KILL after about 2 s of TERM) and
# waits for before the run's folder goes. Real model turns, so it runs on demand only.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=../../scripts/cool.sh
source "$CLIENT/../scripts/cool.sh"

say() { printf '\033[1;35m[live]\033[0m %s\n' "$*" >&2; }
# shellcheck source=live-signins.sh
source "$CLIENT/scripts/live-signins.sh"
# shellcheck source=live-queue.sh
source "$CLIENT/scripts/live-queue.sh"

if [[ "${1:-}" != --budget || ! "${2:-}" =~ ^[0-9]+(\.[0-9]+)?$ ]]; then
  echo "usage: live-tests.sh --budget S [TEST NAME FILTER...]" >&2
  exit 64
fi
BUDGET="$2"
shift 2
# Wall-clock seconds a tree may run, beside its queueing, before all are ended, whole.
DEADLINE="$(awk -v b="$BUDGET" 'BEGIN { d = 2 * b; print (d == int(d)) ? d : int(d) + 1 }')"
# Read and validate before live_signins clears CCM_LIVE_* so child trees never inherit test timing overrides and
# invalid values never fail inside finish() before RUN is removed.
LEAK_WAIT_TRIES="${CCM_LIVE_LEAK_WAIT_TRIES:-25}"
[[ "$LEAK_WAIT_TRIES" =~ ^[0-9]+$ ]] || LEAK_WAIT_TRIES=25
TERM_TRIES="${CCM_LIVE_TERM_TRIES:-20}"
[[ "$TERM_TRIES" =~ ^[0-9]+$ ]] || TERM_TRIES=20
POLL_S="${CCM_LIVE_POLL_S:-0.2}"
[[ "$POLL_S" =~ ^[0-9]+(\.[0-9]+)?$ ]] || POLL_S=0.2
STOP_POLL_S="${CCM_LIVE_STOP_POLL_S:-0.1}"
[[ "$STOP_POLL_S" =~ ^[0-9]+(\.[0-9]+)?$ ]] || STOP_POLL_S=0.1

live_signins

live_run ccm-live
WORKERS=()

# Whether worker PID still runs: one that exited stays a zombie until `wait`, which a signal still reaches.
running() {
  local state
  state="$(ps -o stat= -p "$1" 2>/dev/null || true)"
  [[ -n "$state" && "$state" != Z* ]]
}

workers_running() {
  local pid
  for pid in ${WORKERS[@]+"${WORKERS[@]}"}; do
    if running "$pid"; then return 0; fi
  done
  return 1
}

# Whether a tree still running has had DEADLINE seconds, its queueing for a GPU slot aside.
past_deadline() {
  local i elapsed=$((SECONDS - started))
  [[ $elapsed -ge $DEADLINE ]] || return 1
  for i in "${!WORKERS[@]}"; do
    if running "${WORKERS[$i]}" \
      && awk -v e="$elapsed" -v q="$(queued_by "$(date +%s)" "${LOGS[$i]}")" -v d="$DEADLINE" 'BEGIN { exit !(e - q >= d) }'; then
      return 0
    fi
  done
  return 1
}

# Whether a worker, or a process in a group one leads, still runs.
groups_running() {
  workers_running && return 0
  local pid
  for pid in ${WORKERS[@]+"${WORKERS[@]}"}; do
    if ps -A -o pgid=,stat= | awk -v g="$pid" '$1 == g && $2 !~ /^Z/ { found = 1 } END { exit !found }'; then return 0; fi
  done
  return 1
}

# Ends each tree's process group (cargo, the test binary, ccm-app; the CLIs' own groups die with the process that
# holds their watchdog's lifeline) and waits for it, so nothing writes into the run's folder once it goes. A worker
# signalled before its setpgrp leads no group yet, so it is signalled by pid as well, and again every 0.1 s while it or
# its group lives, which catches one whose setpgrp ran in between: TERM for about 2 s, then KILL, which none resists.
stop_workers() {
  local pid tries signal=TERM max_tries=$((TERM_TRIES + 20))
  for tries in $(seq "$max_tries"); do
    if [[ $tries -gt $TERM_TRIES ]]; then signal=KILL; fi
    for pid in ${WORKERS[@]+"${WORKERS[@]}"}; do
      kill "-$signal" -- "-$pid" 2>/dev/null || true
      kill "-$signal" "$pid" 2>/dev/null || true
    done
    groups_running || break
    sleep "$STOP_POLL_S"
  done
  for pid in ${WORKERS[@]+"${WORKERS[@]}"}; do
    wait "$pid" 2>/dev/null || true
  done
  WORKERS=()
}

finish() {
  local rc=$?
  stop_workers
  # A stopped tree's CLIs end with their watchdogs, a moment after it: give them about 5 s.
  live_settle "$LEAK_WAIT_TRIES" "$POLL_S" || [[ $rc -ne 0 ]] || rc=1
  rm -rf "$RUN"
  if [[ $rc == 0 ]]; then say "PASS"; else say "FAIL (exit $rc)"; fi
  exit "$rc"
}
trap finish EXIT
trap 'exit 130' INT TERM

live_versions

# Before the trees start: app-tests.sh would otherwise clean while the others run.
"$CLIENT/../scripts/own-target.sh" "$CLIENT"
"$CLIENT/../scripts/own-target.sh" "$CLIENT/.."
cd "$CLIENT"
# Built first, so a compile error spends no model turn. ccm-core goes with ccm-ui, whose features match the workspace's.
cargo test -q -p ccm-core -p ccm-ui --locked --test integration --no-run
cargo test -q -p ccm-app --locked --no-run

app_filters=("$@")
if [[ "$#" -eq 0 ]]; then app_filters=(live::); fi
# Run in the background, `exec`s a command in a new process group it leads, so `$!` is both its pid and the group's id.
own_group() { exec perl -e 'setpgrp(0, 0) or die "setpgrp: $!"; exec @ARGV or die "$ARGV[0]: $!"' "$@"; }

say "running the trees (deadline ${DEADLINE}s); their logs follow once all end"
# In the order of WORKERS.
LOGS=("$RUN/core.log" "$RUN/opencode.log" "$RUN/app.log")
set +e
# OpenCode's tests come last by name and wait for no model, so beside the others they add nothing to the run's time. Four at
# once, since each has a service of up to 350 MB.
own_group cargo test -p ccm-core -p ccm-ui --locked --test integration -- --ignored --nocapture --skip opencode_ ${1+"$@"} >"$RUN/core.log" 2>&1 &
core=$!
WORKERS+=("$core")
own_group cargo test -p ccm-core -p ccm-ui --locked --test integration -- --ignored --nocapture --test-threads 4 \
  --skip claude_ --skip agy_ --skip codex_ ${1+"$@"} >"$RUN/opencode.log" 2>&1 &
opencode=$!
WORKERS+=("$opencode")
# --nocapture as the integration run's: a walk the deadline ends still shows the marks it passed.
own_group "$CLIENT/scripts/app-tests.sh" "${app_filters[@]}" -- --ignored --nocapture >"$RUN/app.log" 2>&1 &
app=$!
WORKERS+=("$app")
# Polled, never a bare `wait`, so a hung tree meets the deadline and a TERM to the runner is heard within 0.2 s.
started=$SECONDS
late=0
while workers_running; do
  if past_deadline; then
    late=1
    stop_workers
    break
  fi
  sleep "$POLL_S"
done
wait "$core"
core_status=$?
wait "$opencode"
opencode_status=$?
wait "$app"
app_status=$?
WORKERS=()
set -e
sed 's/^/[core] /' "$RUN/core.log"
sed 's/^/[opencode] /' "$RUN/opencode.log"
sed 's/^/[app] /' "$RUN/app.log"
if [[ $late == 1 ]]; then
  say "a tree still ran after ${DEADLINE}s beside its queueing for a GPU slot (2× the ${BUDGET}s budget); ended them all"
  exit 1
fi
status=$core_status
if [[ "$status" -eq 0 ]]; then status=$opencode_status; fi
if [[ "$status" -eq 0 ]]; then status=$app_status; fi

# How many tests passed in the target whose `Running` line matches PATTERN.
passed() {
  awk -v pat="$2" '
    /^ *Running / { on = ($0 ~ pat); next }
    on && /^test result: / { for (i = 2; i <= NF; i++) if ($i == "passed;") n += $(i - 1) }
    END { print n + 0 }' "$1"
}
core_passed="$(passed "$RUN/core.log" '/integration-[0-9a-f]+\)$')"
opencode_passed="$(passed "$RUN/opencode.log" '/integration-[0-9a-f]+\)$')"
app_passed="$(passed "$RUN/app.log" '/live-[0-9a-f]+\)$')"
say "passed: $core_passed integration, $opencode_passed of OpenCode's, $app_passed live"
# tallied STATE PROVIDER LOG...: how many `ccm-live-test: STATE PROVIDER` lines (extended regexes) the logs hold, a
# --nocapture one possibly after other output on its line.
tallied() {
  local state="$1" provider="$2"
  shift 2
  cat "$@" | grep -cE "ccm-live-test: $state $provider " || true
}
counts=""
for provider in claude agy codex opencode; do
  ran="$(tallied ran "$provider" "${LOGS[@]}")"
  skipped="$(tallied skipped "$provider" "${LOGS[@]}")"
  counts="${counts:+$counts; }$provider $ran ran, $skipped skipped"
  # Targeted: named by a filter, or with none, every provider signed in, and OpenCode unless its tests found no program. The
  # one on a real model skips without a key too, so a skip alone says nothing.
  targeted=0
  if [[ "$#" -eq 0 ]]; then
    case $provider in
      codex) if [[ -n "${CCM_LIVE_CODEX_AUTH:-}" ]]; then targeted=1; fi ;;
      opencode) if [[ "$(tallied skipped 'opencode [^ ]+ not installed:' "${LOGS[@]}")" -eq 0 ]]; then targeted=1; fi ;;
      *) targeted=1 ;;
    esac
  else
    for filter in "$@"; do
      if [[ "$filter" == *"$provider"* ]]; then targeted=1; fi
    done
  fi
  if [[ "$status" -eq 0 && $targeted == 1 && "$ran" -eq 0 ]]; then
    say "$provider ran no test ($skipped skipped) though the run targets it: ${*:-(no filter)}"
    status=1
  fi
done
say "$counts"
while read -r found; do say "opencode $found"; done < <(cat "${LOGS[@]}" | sed -n 's/.*ccm-live-opencode: //p' | sort -u)
# A failed run keeps its own exit code: its panic, not the count, is the diagnosis. A filter may match one tree only.
if [[ "$status" -eq 0 ]]; then
  if [[ "$#" -eq 0 && ("$core_passed" -lt 1 || "$app_passed" -lt 1) ]] || [[ $((core_passed + opencode_passed + app_passed)) -lt 1 ]]; then
    say "a tree passed no test: ${*:-(no filter)}"
    status=1
  fi
  core_tallied="$(tallied '(ran|skipped)' '[a-z]+' "$RUN/core.log" "$RUN/opencode.log")"
  if [[ "$core_tallied" -ne $((core_passed + opencode_passed)) ]]; then
    say "$((core_passed + opencode_passed)) integration tests passed but $core_tallied printed a ccm-live-test line: declare each with live! in ccm-core/tests/integration/main.rs"
    status=1
  fi
fi

read -r secs queued finished <<<"$(slowest "${LOGS[@]}")"
if [[ -z "$secs" ]]; then
  say "no cargo test printed a finished in"
  secs="?"
  [[ "$status" -ne 0 ]] || status=1
elif [[ "$status" -eq 0 ]] && awk -v s="$secs" -v b="$BUDGET" 'BEGIN { exit !(s >= b) }'; then
  say "over budget: ${secs}s >= ${BUDGET}s"
  status=1
fi
if [[ "${queued:-0.00}" == 0.00 ]]; then
  say "the slowest tree finished in ${secs}s (budget ${BUDGET}s)"
else
  say "the slowest tree ran ${secs}s (budget ${BUDGET}s): it finished in ${finished}s, ${queued}s of them queueing for a GPU slot"
fi
exit "$status"
