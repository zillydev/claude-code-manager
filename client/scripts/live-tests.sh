#!/usr/bin/env bash
# client/scripts/live-tests.sh --budget S [TEST NAME FILTER...] (`make test-client-live`): every live test against the
# installed claude and agy, both trees at once: ccm-core's integration tests (RealBackend) and ccm-app's live walks (the
# binary, through app-tests.sh; default filter live::). Every test makes its own sandbox
# (crates/ccm-core/tests/shared/live_sandbox.rs); this script only hands down the sign-ins: ~/.claude-code-oauth-token as
# CLAUDE_CODE_OAUTH_TOKEN, and the signed-in agy home's .gemini (scripts/real-agy.sh) as CCM_LIVE_AGY_AUTH, whose auth
# files each sandbox copies. Neither sign-in is used up by a copy (Google keeps agy's refresh token), so the tests run
# in parallel and no run waits on another checkout's. The temp dir is this user's own (getconf DARWIN_USER_TEMP_DIR),
# never an inherited TMPDIR, and exits 2 if it lies in ~/Library, ~/.claude, ~/.gemini, ~/.codex or <config>/claude-code-manager.
# It exits 2 naming the one-time sign-in when either is missing, and fails when a tree passed no test, the largest cargo
# `finished in` is at least S seconds, or a process group a test ran or a process naming a test's session outlives the
# run. Each tree runs in a process group of its own, which an INT or TERM ends and waits for before the run's folder
# goes. Real model turns, so it runs on demand only.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"

say() { printf '\033[1;35m[live]\033[0m %s\n' "$*" >&2; }

if [[ "${1:-}" != --budget || ! "${2:-}" =~ ^[0-9]+(\.[0-9]+)?$ ]]; then
  echo "usage: live-tests.sh --budget S [TEST NAME FILTER...]" >&2
  exit 64
fi
BUDGET="$2"
shift 2

# Nothing inherited may sign a CLI in another way or point it at another store: the sandboxes' own sign-ins only.
for v in $(compgen -e); do
  if [[ "$v" =~ ^(AGY_|GEMINI_|ANTIGRAVITY_|CLAUDE|CCM_AGY_|ANTHROPIC_|GOOGLE_) ]]; then unset "$v"; fi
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

# Ends each tree's process group (cargo, the test binary, ccm-app; the CLIs' own groups die with the process that
# holds their watchdog's lifeline) and waits for it, so nothing writes into the run's folder once it goes.
stop_workers() {
  local pid
  for pid in ${WORKERS[@]+"${WORKERS[@]}"}; do
    kill -TERM -- "-$pid" 2>/dev/null || true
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

cd "$CLIENT"
# Built first, so a compile error spends no model turn.
cargo test -q -p ccm-core --locked --test integration --no-run
cargo test -q -p ccm-app --locked --no-run

export CCM_LIVE_RUN="$RUN"
app_filters=("$@")
if [[ "$#" -eq 0 ]]; then app_filters=(live::); fi
# Run in the background, `exec`s a command in a new process group it leads, so `$!` is both its pid and the group's id.
own_group() { exec perl -e 'setpgrp(0, 0) or die "setpgrp: $!"; exec @ARGV or die "$ARGV[0]: $!"' "$@"; }

say "running both trees; their logs follow once both end"
set +e
own_group cargo test -p ccm-core --locked --test integration -- --ignored --nocapture ${1+"$@"} >"$RUN/core.log" 2>&1 &
core=$!
own_group "$CLIENT/scripts/app-tests.sh" "${app_filters[@]}" -- --ignored --show-output >"$RUN/app.log" 2>&1 &
app=$!
WORKERS=("$core" "$app")
wait "$core"
core_status=$?
wait "$app"
app_status=$?
WORKERS=()
set -e
sed 's/^/[core] /' "$RUN/core.log"
sed 's/^/[app] /' "$RUN/app.log"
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
# A failed run keeps its own exit code: its panic, not the count, is the diagnosis. A filter may match one tree only.
if [[ "$status" -eq 0 ]]; then
  if [[ "$#" -eq 0 && ("$core_passed" -lt 1 || "$app_passed" -lt 1) ]] || [[ $((core_passed + app_passed)) -lt 1 ]]; then
    say "a tree passed no test: ${*:-(no filter)}"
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
