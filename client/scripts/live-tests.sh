#!/usr/bin/env bash
# client/scripts/live-tests.sh --budget S [TEST NAME FILTER...] (`make test-client-live`): every live test against the
# installed claude, agy and codex, both trees at once: ccm-core's integration tests (RealBackend) and ccm-app's live walks (the
# binary, through app-tests.sh; default filter live::). Every test makes its own sandbox
# (crates/ccm-core/tests/shared/live_sandbox.rs); this script only hands down the sign-ins: ~/.claude-code-oauth-token as
# CLAUDE_CODE_OAUTH_TOKEN, the signed-in agy home's .gemini (scripts/real-agy.sh) as CCM_LIVE_AGY_AUTH, whose auth
# files each sandbox copies, and a copy of ~/.codex/auth.json in the run's folder with an empty refresh token
# (kb agents/codex-sandbox-home-auth.md) as CCM_LIVE_CODEX_AUTH; with no codex or no Codex sign-in the Codex tests say
# why and skip. No sign-in is used up by a copy (Google keeps agy's refresh token, Codex's copy holds none), so the
# tests run in parallel and no run waits on another checkout's. The temp dir is this user's own (getconf DARWIN_USER_TEMP_DIR),
# never an inherited TMPDIR, and exits 2 if it lies in ~/Library, ~/.claude, ~/.gemini, ~/.codex or <config>/claude-code-manager.
# It exits 2 naming the one-time sign-in when either is missing. Every live test prints `ccm-live-test: ran|skipped
# <provider> <name>` (ccm-core/tests/shared/live_sandbox.rs `tally`), and the run reports each provider's run and skipped
# counts; it fails when a tree passed no test, an integration test passed without that line, a provider ran no test
# that the run targets (Claude and agy always, Codex when signed in, with a filter only those it names), the largest
# cargo `finished in` is at least S seconds, the trees still run 2×S seconds after they started (they are then ended),
# or a process group a test ran or a process naming a test's session outlives the run. Each tree runs in a process
# group of its own, which a deadline, an INT or a TERM ends (KILL after about 2 s of TERM) and waits for before the
# run's folder goes. Real model turns, so it runs on demand only.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"

say() { printf '\033[1;35m[live]\033[0m %s\n' "$*" >&2; }

if [[ "${1:-}" != --budget || ! "${2:-}" =~ ^[0-9]+(\.[0-9]+)?$ ]]; then
  echo "usage: live-tests.sh --budget S [TEST NAME FILTER...]" >&2
  exit 64
fi
BUDGET="$2"
shift 2
# Wall-clock seconds the trees may run before they are ended, whole.
DEADLINE="$(awk -v b="$BUDGET" 'BEGIN { d = 2 * b; print (d == int(d)) ? d : int(d) + 1 }')"

# Nothing inherited may sign a CLI in another way or point it at another store: the sandboxes' own sign-ins only.
for v in $(compgen -e); do
  if [[ "$v" =~ ^(AGY_|GEMINI_|ANTIGRAVITY_|CLAUDE|CCM_AGY_|CCM_LIVE_|ANTHROPIC_|GOOGLE_|CODEX_|OPENAI_) ]]; then unset "$v"; fi
done

for cli in claude agy; do
  command -v "$cli" >/dev/null || { say "no $cli on PATH"; exit 1; }
done
TOKEN_FILE="$HOME/.claude-code-oauth-token"
AGY_AUTH="${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager/agents/agy-home/.gemini"
if [[ ! -s "$TOKEN_FILE" ]]; then
  say "no Claude sign-in in $TOKEN_FILE; make one once, in your own terminal: claude setup-token, then save the token there (chmod 600)"
  exit 2
fi
if [[ ! -s "$AGY_AUTH/antigravity-cli/antigravity-oauth-token" ]]; then
  say "agy is not signed in under ${AGY_AUTH%/.gemini}; sign it in once, in your own terminal: $(cd "$CLIENT/.." && pwd -P)/scripts/real-agy.sh login"
  exit 2
fi
CLAUDE_CODE_OAUTH_TOKEN="$(tr -d '[:space:]' <"$TOKEN_FILE")"
export CLAUDE_CODE_OAUTH_TOKEN CCM_LIVE_AGY_AUTH="$AGY_AUTH" AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1

# Every test writes under the temp dir before ccm-app's guard runs, so an inherited TMPDIR never chooses it.
TMPDIR="$(getconf DARWIN_USER_TEMP_DIR 2>/dev/null || true)"
TMPDIR="$(cd "${TMPDIR:-/tmp}" && pwd -P)"
export TMPDIR
for own in "$HOME/Library" "$HOME/.claude" "$HOME/.gemini" "$HOME/.codex" "${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager"; do
  own="$( (cd "$own" 2>/dev/null && pwd -P) || printf '%s' "$own")"
  if [[ "$TMPDIR/" == "$own/"* ]]; then
    say "the temp dir $TMPDIR is under $own, the user's own"
    exit 2
  fi
done

RUN="$(mktemp -d "$TMPDIR/ccm-live.XXXXXX")"
mkdir "$RUN/groups" "$RUN/sessions"
WORKERS=()

# Every process group the tests recorded that still has a member, and every process naming a session they recorded:
# one file per record (ccm-core/tests/shared/live_sandbox.rs `record`), so parallel tests never interleave.
leaks() {
  local pgid id
  while read -r pgid; do
    if [[ -n "$pgid" ]] && kill -0 -- "-$pgid" 2>/dev/null; then echo "group $pgid: $(pgrep -g "$pgid" | tr '\n' ' ')"; fi
  done < <(cat "$RUN"/groups/* 2>/dev/null)
  while read -r id; do
    [[ -n "$id" ]] && pgrep -lf "$id" || true
  done < <(cat "$RUN"/sessions/* 2>/dev/null)
}

# Whether a worker still runs: one that exited stays a zombie until `wait`, which a signal still reaches.
workers_running() {
  local pid state
  for pid in ${WORKERS[@]+"${WORKERS[@]}"}; do
    state="$(ps -o stat= -p "$pid" 2>/dev/null || true)"
    if [[ -n "$state" && "$state" != Z* ]]; then return 0; fi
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
  local pid tries signal=TERM
  for tries in $(seq 40); do
    if [[ $tries -gt 20 ]]; then signal=KILL; fi
    for pid in ${WORKERS[@]+"${WORKERS[@]}"}; do
      kill "-$signal" -- "-$pid" 2>/dev/null || true
      kill "-$signal" "$pid" 2>/dev/null || true
    done
    groups_running || break
    sleep 0.1
  done
  for pid in ${WORKERS[@]+"${WORKERS[@]}"}; do
    wait "$pid" 2>/dev/null || true
  done
  WORKERS=()
}

finish() {
  local rc=$? left tries=0
  stop_workers
  # A stopped tree's CLIs end with their watchdogs, a moment after it: give them about 5 s.
  left="$(leaks)"
  while [[ -n "$left" && $tries -lt 25 ]]; do
    sleep 0.2
    tries=$((tries + 1))
    left="$(leaks)"
  done
  if [[ -n "$left" ]]; then
    say "processes outlived the tests:"
    printf '%s\n' "$left" >&2
    [[ $rc -ne 0 ]] || rc=1
  fi
  rm -rf "$RUN"
  if [[ $rc == 0 ]]; then say "PASS"; else say "FAIL (exit $rc)"; fi
  exit "$rc"
}
trap finish EXIT
trap 'exit 130' INT TERM

# Asked in the run folder, so not even a version check reads or writes the user's ~/.claude or ~/.gemini.
mkdir -p "$RUN/version"
say "claude $(cd "$RUN/version" && CLAUDE_CONFIG_DIR="$RUN/version" claude --version 2>/dev/null | head -1)"
say "agy $(cd "$RUN/version" && HOME="$RUN/version" AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1 agy --version 2>/dev/null | head -1)"
# Codex's sign-in, copied with its refresh token emptied, so no sandbox can rotate (and so sign out) the user's own.
CODEX_AUTH="$HOME/.codex/auth.json"
if ! command -v codex >/dev/null; then
  say "codex: none on PATH; the Codex tests skip"
elif [[ ! -s "$CODEX_AUTH" ]]; then
  say "codex: no sign-in in $CODEX_AUTH; the Codex tests skip (sign in once, in your own terminal: codex login)"
else
  say "codex $(cd "$RUN/version" && CODEX_HOME="$RUN/version" codex --version 2>/dev/null | head -1)"
  (umask 077 && python3 -I -c '
import datetime, json, sys
auth = json.load(open(sys.argv[1]))
auth.setdefault("tokens", {})["refresh_token"] = ""
auth["last_refresh"] = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ")
open(sys.argv[2], "w").write(json.dumps(auth))
' "$CODEX_AUTH" "$RUN/codex-auth.json")
  export CCM_LIVE_CODEX_AUTH="$RUN/codex-auth.json"
fi

cd "$CLIENT"
# Built first, so a compile error spends no model turn.
cargo test -q -p ccm-core --locked --test integration --no-run
cargo test -q -p ccm-app --locked --no-run

export CCM_LIVE_RUN="$RUN"
app_filters=("$@")
if [[ "$#" -eq 0 ]]; then app_filters=(live::); fi
# Run in the background, `exec`s a command in a new process group it leads, so `$!` is both its pid and the group's id.
own_group() { exec perl -e 'setpgrp(0, 0) or die "setpgrp: $!"; exec @ARGV or die "$ARGV[0]: $!"' "$@"; }

say "running both trees (deadline ${DEADLINE}s); their logs follow once both end"
set +e
own_group cargo test -p ccm-core --locked --test integration -- --ignored --nocapture ${1+"$@"} >"$RUN/core.log" 2>&1 &
core=$!
WORKERS+=("$core")
# --nocapture as the integration run's: a walk the deadline ends still shows the marks it passed.
own_group "$CLIENT/scripts/app-tests.sh" "${app_filters[@]}" -- --ignored --nocapture >"$RUN/app.log" 2>&1 &
app=$!
WORKERS+=("$app")
# Polled, never a bare `wait`, so a hung tree meets the deadline and a TERM to the runner is heard within 0.2 s.
started=$SECONDS
late=0
while workers_running; do
  if [[ $((SECONDS - started)) -ge $DEADLINE ]]; then
    late=1
    stop_workers
    break
  fi
  sleep 0.2
done
wait "$core"
core_status=$?
wait "$app"
app_status=$?
WORKERS=()
set -e
sed 's/^/[core] /' "$RUN/core.log"
sed 's/^/[app] /' "$RUN/app.log"
if [[ $late == 1 ]]; then
  say "the trees still ran ${DEADLINE}s after they started (2× the ${BUDGET}s budget); ended them"
  exit 1
fi
status=$core_status
if [[ "$status" -eq 0 ]]; then status=$app_status; fi

# How many tests passed in the target whose `Running` line matches PATTERN.
passed() {
  awk -v pat="$2" '
    /^ *Running / { on = ($0 ~ pat); next }
    on && /^test result: / { for (i = 2; i <= NF; i++) if ($i == "passed;") n += $(i - 1) }
    END { print n + 0 }' "$1"
}
core_passed="$(passed "$RUN/core.log" '/integration-[0-9a-f]+\)$')"
app_passed="$(passed "$RUN/app.log" '/live-[0-9a-f]+\)$')"
say "passed: $core_passed integration, $app_passed live"
# tallied STATE PROVIDER LOG...: how many `ccm-live-test: STATE PROVIDER` lines (extended regexes) the logs hold, a
# --nocapture one possibly after other output on its line.
tallied() {
  local state="$1" provider="$2"
  shift 2
  cat "$@" | grep -cE "ccm-live-test: $state $provider " || true
}
counts=""
for provider in claude agy codex; do
  ran="$(tallied ran "$provider" "$RUN/core.log" "$RUN/app.log")"
  skipped="$(tallied skipped "$provider" "$RUN/core.log" "$RUN/app.log")"
  counts="${counts:+$counts; }$provider $ran ran, $skipped skipped"
  # Targeted: named by a filter, or with none, every provider signed in.
  targeted=0
  if [[ "$#" -eq 0 ]]; then
    if [[ $provider != codex || -n "${CCM_LIVE_CODEX_AUTH:-}" ]]; then targeted=1; fi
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
# A failed run keeps its own exit code: its panic, not the count, is the diagnosis. A filter may match one tree only.
if [[ "$status" -eq 0 ]]; then
  if [[ "$#" -eq 0 && ("$core_passed" -lt 1 || "$app_passed" -lt 1) ]] || [[ $((core_passed + app_passed)) -lt 1 ]]; then
    say "a tree passed no test: ${*:-(no filter)}"
    status=1
  fi
  core_tallied="$(tallied '(ran|skipped)' '[a-z]+' "$RUN/core.log")"
  if [[ "$core_tallied" -ne "$core_passed" ]]; then
    say "$core_passed integration tests passed but $core_tallied printed a ccm-live-test line: declare each with live! in ccm-core/tests/integration/main.rs"
    status=1
  fi
fi

secs="$(cat "$RUN/core.log" "$RUN/app.log" | sed -n 's/^test result: .*finished in \([0-9.]*\)s$/\1/p' | sort -n | tail -1)"
if [[ -z "$secs" ]]; then
  say "no cargo test printed a finished in"
  secs="?"
  [[ "$status" -ne 0 ]] || status=1
elif [[ "$status" -eq 0 ]] && awk -v s="$secs" -v b="$BUDGET" 'BEGIN { exit !(s >= b) }'; then
  say "over budget: ${secs}s >= ${BUDGET}s"
  status=1
fi
say "the slowest tree finished in ${secs}s (budget ${BUDGET}s)"
exit "$status"
