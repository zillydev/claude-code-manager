#!/usr/bin/env bash
# client/scripts/tests/live_tests_test.sh: live-tests.sh on a scratch copy of client/scripts under a scratch HOME
# holding the three sign-ins, with a stub cargo that prints a canned integration log per tree, a stub app-tests.sh that prints a
# canned multi-target log, and stub claude, agy and codex on PATH. A missing Claude or agy sign-in exits 2 before
# anything runs, a missing Codex one only skips the Codex tests; the token, agy's auth folder and a copy of Codex's
# auth.json with its refresh token emptied (the user's own untouched) reach the trees while the inherited
# CLAUDE*/ANTHROPIC_*/CCM_AGY_*/CODEX_*/OPENAI_*/OPENCODE* variables do not but for CCM_LIVE_OPENCODE_KEY, nor what the
# user's shell files export; neither the token nor that key is ever printed; an inherited TMPDIR is never used, and a user temp dir inside the user's own folders exits 2;
# each tree that signs in must pass a test (a filter may match one) and the slowest stay under the budget, while a failed run keeps
# its own exit code; each provider's run and skipped tests are counted apart, and a provider the run targets that ran
# none fails it, as does an integration test that printed no ccm-live-test line; OpenCode's tests may all skip where none is
# installed, and the version they ran is named; a process group a test recorded that outlives the run fails it, a failed one
# included, as does any process with a file of the run open, of which the runner ends OpenCode's service and the daemon's
# shim and names the rest; trees still running at the deadline (2× the budget) are ended,
# with KILL when they ignore TERM; queueing for a GPU slot counts in neither the budget nor the deadline; and a TERM to the runner ends the trees before it exits. Nothing real runs: no
# CLI, no model turn.
set -Eeuo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/live-tests-test.XXXXXX")"
TMP="$(cd "$TMP" && pwd -P)"
bg_pids=()
bg_names=()
hang_deadline="$((300 + $$ % 100))"
hang_term="$((400 + $$ % 100))"
hang_early="$((500 + $$ % 100))"
hang_service="$((600 + $$ % 100))"
cleanup() {
  local rc=$? pid f tries alive
  # Signal any still-running live-tests.sh runners with TERM first so their finish() tears down setpgrp workers.
  for f in "$TMP"/bg-*.pid; do
    [[ -f "$f" ]] || continue
    pid="$(cat "$f" 2>/dev/null || true)"
    [[ -n "$pid" ]] && kill -TERM "$pid" 2>/dev/null || true
  done
  for pid in "${bg_pids[@]+"${bg_pids[@]}"}"; do
    kill -TERM "$pid" 2>/dev/null || true
  done
  for tries in $(seq 20); do
    alive=0
    for f in "$TMP"/bg-*.pid; do
      [[ -f "$f" ]] || continue
      pid="$(cat "$f" 2>/dev/null || true)"
      if [[ -n "$pid" ]] && kill -0 "$pid" 2>/dev/null; then alive=1; fi
    done
    for pid in "${bg_pids[@]+"${bg_pids[@]}"}"; do
      if kill -0 "$pid" 2>/dev/null; then alive=1; fi
    done
    [[ $alive -eq 0 ]] && break
    sleep 0.05
  done
  for f in "$TMP"/bg-*.pid; do
    [[ -f "$f" ]] || continue
    pid="$(cat "$f" 2>/dev/null || true)"
    [[ -n "$pid" ]] && kill -KILL "$pid" 2>/dev/null || true
  done
  for pid in "${bg_pids[@]+"${bg_pids[@]}"}"; do
    kill -KILL "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  done
  pkill -KILL -f "sleep ${hang_deadline}\.4" 2>/dev/null || true
  pkill -KILL -f "sleep ${hang_term}\.[12]" 2>/dev/null || true
  pkill -KILL -f "sleep ${hang_early}\.3" 2>/dev/null || true
  pkill -KILL -f "^/opt/bin/(opencode|ccm _shim|other) ${hang_service}" 2>/dev/null || true
  rm -rf "$TMP"
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT TERM
fail() { echo "live_tests_test: $*" >&2; exit 1; }
trap 'echo "live_tests_test: line $LINENO exited $?" >&2' ERR

TOKEN="sk-ant-oat01-stub-token-never-printed"
HOME_DIR="$TMP/home"
AUTH="$HOME_DIR/.config/claude-code-manager/agents/agy-home/.gemini"
mkdir -p "$TMP/client/scripts" "$TMP/bin" "$AUTH/antigravity-cli"
cp "$CLIENT/scripts/live-tests.sh" "$CLIENT/scripts/live-signins.sh" "$CLIENT/scripts/live-queue.sh" "$TMP/client/scripts/"
mkdir -p "$TMP/scripts"
cp "$CLIENT/../scripts/cool.sh" "$TMP/scripts/"
# What the shells of the user's own terminals export.
for file in .zshenv .zprofile .zshrc .bash_profile; do echo 'export OPENCODE_CONFIG=/elsewhere/own.json' >"$HOME_DIR/$file"; done
printf '#!/bin/sh\n' >"$TMP/scripts/own-target.sh"
chmod +x "$TMP/scripts/own-target.sh"
CODEX_AUTH="$HOME_DIR/.codex/auth.json"
CODEX_SIGNED_IN='{"auth_mode": "chatgpt", "tokens": {"access_token": "codex-access", "refresh_token": "codex-refresh-secret"}, "last_refresh": "2020-01-01T00:00:00Z"}'
signed_in() {
  printf '%s\n' "$TOKEN" >"$HOME_DIR/.claude-code-oauth-token"
  echo '{"token": {}}' >"$AUTH/antigravity-cli/antigravity-oauth-token"
  mkdir -p "$HOME_DIR/.codex"
  printf '%s\n' "$CODEX_SIGNED_IN" >"$CODEX_AUTH"
}
printf '#!/bin/sh\necho "claude 9.9"\n' >"$TMP/bin/claude"
printf '#!/bin/sh\n[ "${AGY_CLI_FORCE_FILE_TOKEN_STORAGE:-}" = 1 ] || exit 1\necho "agy 9.9"\n' >"$TMP/bin/agy"
printf '#!/bin/sh\necho "codex-cli 9.9"\n' >"$TMP/bin/codex"
# getconf: STUB_TEMP as the user's temp dir when set.
cat >"$TMP/bin/getconf" <<'STUB'
#!/bin/sh
if [ -n "${STUB_TEMP:-}" ] && [ "$1" = DARWIN_USER_TEMP_DIR ]; then echo "$STUB_TEMP"; else exec /usr/bin/getconf "$@"; fi
STUB

# Records what reached a tree: its args, the sign-ins, any inherited variable that should have been dropped, and what an
# interactive shell makes of that, with which ccm starts OpenCode's service.
seen='out_dir="${STUB_OUT:-'"$TMP"'}"
  printf "%s\n" "$*" >"$out_dir/args-$1"
  echo "$TMPDIR" >"$out_dir/tmpdir-$1"
  { echo "token=${CLAUDE_CODE_OAUTH_TOKEN:-}"; echo "auth=${CCM_LIVE_AGY_AUTH:-}";
    echo "file_store=${AGY_CLI_FORCE_FILE_TOKEN_STORAGE:-}"; echo "codex_auth=${CCM_LIVE_CODEX_AUTH:+set}";
    echo "opencode_key=${CCM_LIVE_OPENCODE_KEY:-}";
    "$SHELL" -ilc "/usr/bin/env" 2>/dev/null | grep -E "^(CLAUDECODE|ANTHROPIC_|CLAUDE_CONFIG_DIR|CCM_AGY_|CODEX_|OPENAI_|OPENCODE|CCM_OPENCODE_)" || true; } >"$out_dir/env-$1"
  if [ -n "${CCM_LIVE_CODEX_AUTH:-}" ]; then
    { cat "$CCM_LIVE_CODEX_AUTH"; echo; stat -f %Lp "$CCM_LIVE_CODEX_AUTH"; } >"$out_dir/codex-$1"
  fi'
# cargo: builds succeed; the run of OpenCode's tests records, prints STUB_OPENCODE_LOG and exits STUB_OPENCODE_RC; that of the
# others records, prints STUB_CORE_LOG, notes STUB_GROUP as a group a test ran, and exits STUB_CORE_RC; with STUB_HANG it first sleeps that long (each tree a sleep of its own length), and with
# STUB_RESIST as well, ignoring TERM (the sleep inherits that).
cat >"$TMP/bin/cargo" <<STUB
#!/usr/bin/env bash
for a in "\$@"; do [[ "\$a" == --no-run ]] && exit 0; done
if [[ "\$*" == *"--skip claude_"* ]]; then
  set -- opencode "\$@"
  $seen
  cat "\${STUB_OPENCODE_LOG:-/dev/null}"
  exit "\${STUB_OPENCODE_RC:-0}"
fi
set -- core "\$@"
$seen
if [[ -n "\${STUB_GROUP:-}" ]]; then echo "\$STUB_GROUP" >"\$CCM_LIVE_RUN/groups/stub"; fi
if [[ -n "\${STUB_BRIEF:-}" ]]; then sleep "\$STUB_BRIEF" >"\$CCM_LIVE_RUN/brief" & fi
if [[ -n "\${STUB_SERVICE:-}" ]]; then
  # What tests leave: each in a group of its own, with a file under the run's folder open.
  for left in opencode "ccm _shim" other; do
    /usr/bin/perl -e 'setpgrp(0, 0); \$0 = "/opt/bin/\$ARGV[0] \$ARGV[1]"; open(STDIN, ">", \$ARGV[2]); sleep' \
      "\$left" "\$STUB_SERVICE" "\$CCM_LIVE_RUN/\$left" >/dev/null 2>&1 &
    echo \$! >"$TMP/pid-\${left%% *}"
    until [[ -e "\$CCM_LIVE_RUN/\$left" ]]; do sleep 0.05; done
  done
fi
if [[ -n "\${STUB_RESIST:-}" ]]; then trap '' TERM; sleep "\$STUB_RESIST.4"; fi
if [[ -n "\${STUB_HANG:-}" ]]; then sleep "\$STUB_HANG.1"; fi
cat "\$STUB_CORE_LOG"
exit "\${STUB_CORE_RC:-0}"
STUB
# app-tests.sh: as the integration run, its group STUB_APP_GROUP (a walk that failed after its CLI went live).
cat >"$TMP/client/scripts/app-tests.sh" <<STUB
#!/usr/bin/env bash
set -- app "\$@"
$seen
if [[ -n "\${STUB_APP_GROUP:-}" ]]; then echo "\$STUB_APP_GROUP" >"\$CCM_LIVE_RUN/groups/walk"; fi
if [[ -n "\${STUB_RESIST:-}" ]]; then trap '' TERM; sleep "\$STUB_RESIST.4"; fi
if [[ -n "\${STUB_HANG:-}" ]]; then sleep "\$STUB_HANG.2"; fi
# STUB_QUEUE: a walk of the live target asks for a GPU slot, gets it after that many seconds and is done. Its lines follow
# the target's own, since a later target's would start the count anew.
if [[ -n "\${STUB_QUEUE:-}" ]]; then
  sed '/Running tests\/live/q' "\$STUB_APP_LOG"
  echo "ccm-gpu-slot: live-claude asks \$(date +%s) -"
  sleep "\$STUB_QUEUE"
  echo "ccm-gpu-slot: live-claude holds \$(date +%s)"
  echo "ccm-gpu-slot: live-claude frees \$(date +%s)"
  sed '1,/Running tests\/live/d' "\$STUB_APP_LOG"
else
  cat "\$STUB_APP_LOG"
fi
exit "\${STUB_APP_RC:-0}"
STUB
# perl (the runner's `own_group`): with STUB_NO_SETPGRP, a worker caught before its setpgrp, still in the runner's
# group, notes the run's folder and waits; otherwise the real one.
cat >"$TMP/bin/perl" <<STUB
#!/usr/bin/env bash
if [[ -n "\${STUB_NO_SETPGRP:-}" ]]; then
  out_dir="\${STUB_OUT:-$TMP}"
  echo "\$CCM_LIVE_RUN" >"\$out_dir/early-run"
  touch "\$out_dir/early-\$\$"
  exec sleep "\$STUB_NO_SETPGRP.3"
fi
exec /usr/bin/perl "\$@"
STUB
chmod +x "$TMP/bin/"* "$TMP/client/scripts/"*.sh

# result PASSED FAILED [SECS]: a libtest summary line; SECS empty leaves the `finished in` out.
result() {
  local verdict=ok
  if [[ "$2" != 0 ]]; then verdict=FAILED; fi
  echo "running $(($1 + $2)) tests"
  echo "test result: $verdict. $1 passed; $2 failed; 0 ignored; 0 measured; 1 filtered out${3:+; finished in $3s}"
}
# tally CORE_PASSED: the ccm-live-test lines of that many integration tests, CODEX (ran or skipped) for the first,
# Agy's the second, Claude's the rest; with UNTALLIED, the last prints none.
tally() {
  local i n="$1"
  if [[ -n "${UNTALLIED:-}" ]]; then n=$((n - 1)); fi
  for ((i = 0; i < n; i++)); do
    case $i in
      0) echo "ccm-live-test: $CODEX codex codex_t$i${CODEX_WHY:-}" ;;
      1) echo "test agy_t$i ... ccm-live-test: ran agy agy_t$i" ;;
      *) echo "ccm-live-test: ran claude claude_t$i" ;;
    esac
  done
}
# canned CORE_PASSED APP_PASSED SECS [APP_FAILED]: the integration target's log, that of OpenCode's two tests (OPENCODE: ran,
# skipped where none is installed, gone but for the one that skips without a key, or unnamed by a filter), and ccm-app's as app-tests.sh prints
# it (the tooling test, the bin's and the offline target's empty runs, then the live target, whose one test walks
# each provider).
canned() {
  {
    echo "     Running tests/integration/main.rs (target/debug/deps/integration-51f344a0d812ffb7)"
    tally "$1"
    result "$1" 0 "$3"
  } >"$TMP/core.log"
  {
    echo "     Running tests/integration/main.rs (target/debug/deps/integration-51f344a0d812ffb7)"
    if [[ $OPENCODE != unnamed ]]; then echo "ccm-live-test: skipped opencode opencode_real: CCM_LIVE_OPENCODE_KEY holds no key"; fi
    case $OPENCODE in
      ran) printf 'ccm-live-test: ran opencode opencode_t\ntest opencode_t ... ccm-live-opencode: 9.9 /opt/bin/opencode\n' ;;
      skipped) echo "ccm-live-test: skipped opencode opencode_t: not installed: none found" ;;
    esac
    case $OPENCODE in unnamed) result 0 0 "${3:+0.50}" ;; gone) result 1 0 "${3:+0.50}" ;; *) result 2 0 "${3:+0.50}" ;; esac
  } >"$TMP/opencode.log"
  {
    echo "     Running unittests src/main.rs (target/debug/deps/ccm_app-909aded68de9e39e)"
    result 1 0 "${3:+0.00}"
    echo "     Running unittests src/main.rs (target/debug/deps/ccm_app-909aded68de9e39e)"
    result 0 0 "${3:+0.00}"
    echo "     Running tests/offline/main.rs (target/debug/deps/offline-51f344a0d812ffb7)"
    result 0 0 "${3:+0.00}"
    echo "     Running tests/live/main.rs (target/debug/deps/live-33266d130431af63)"
    if [[ "$2" -gt 0 ]]; then
      printf 'ccm-live-test: ran %s live-%s\n' claude claude agy agy
      echo "ccm-live-test: $CODEX codex live-codex${CODEX_WHY:-}"
      case $OPENCODE in
        ran) echo "ccm-live-test: ran opencode live-opencode" ;;
        skipped) echo "ccm-live-test: skipped opencode live-opencode: not installed: none found" ;;
      esac
    fi
    result "$2" "${4:-0}" "$3"
  } >"$TMP/app.log"
}
CODEX=ran OPENCODE=ran
OPENCODE_KEY="stub-opencode-key-never-printed"

export CCM_LIVE_LEAK_WAIT_TRIES=2 CCM_LIVE_TERM_TRIES=3 CCM_LIVE_POLL_S=0.05 CCM_LIVE_STOP_POLL_S=0.05

# Runs live-tests.sh with the inherited variables a Claude Code session carries; its output lands in $out.
live() {
  local rc=0
  rm -f "$TMP"/args-* "$TMP"/env-* "$TMP"/codex-*
  env -u XDG_CONFIG_HOME TMPDIR="$HOME_DIR/Library/tmp" "$@" HOME="$HOME_DIR" STUB_CORE_LOG="$TMP/core.log" STUB_APP_LOG="$TMP/app.log" CLAUDECODE=1 \
    STUB_OPENCODE_LOG="$TMP/opencode.log" \
    ANTHROPIC_API_KEY=k CLAUDE_CONFIG_DIR=/elsewhere CCM_AGY_ROOT=/elsewhere CODEX_HOME=/elsewhere OPENAI_API_KEY=k \
    OPENCODE_DB=/elsewhere/own.db CCM_OPENCODE_HOME=/elsewhere CCM_LIVE_OPENCODE_KEY="$OPENCODE_KEY" \
    SHELL=/bin/bash ZDOTDIR="$HOME_DIR" \
    CCM_LIVE_CODEX_AUTH=/elsewhere/auth.json PATH="$TMP/bin:$PATH" \
    bash "$TMP/client/scripts/live-tests.sh" --budget "${BUDGET:-45}" ${FILTER:-} >"$TMP/out" 2>&1 </dev/null || rc=$?
  out="$(cat "$TMP/out")"
  return "$rc"
}
expect_exit() {
  local want="$1" rc=0
  shift
  live "$@" || rc=$?
  [[ "$rc" == "$want" ]] || fail "$* exited $rc, not $want: $out"
  ! grep -qF -- "$TOKEN" <<<"$out" || fail "the token was printed: $out"
  ! grep -qF -- "$OPENCODE_KEY" <<<"$out" || fail "OpenCode's key was printed: $out"
}
says() { grep -qF -- "$1" <<<"$out" || fail "no \"$1\" in: $out"; }
says_not() { ! grep -qF -- "$1" <<<"$out" || fail "\"$1\" in: $out"; }
ran_tests() { [[ -f "$TMP/args-core" && -f "$TMP/args-opencode" && -f "$TMP/args-app" ]] || fail "a tree never ran: $out"; }
ran_no_tests() { [[ ! -f "$TMP/args-core" && ! -f "$TMP/args-opencode" && ! -f "$TMP/args-app" ]] || fail "a tree ran: $out"; }

signed_in
mkdir -p "$HOME_DIR/Library/tmp"
canned 18 1 12.00

# Run the wall-clock deadline and signal tests alongside the fast cases in isolated scratch copies.
BG_HOME="$TMP/bg-home"
cp -R "$HOME_DIR" "$BG_HOME"
cp "$TMP/core.log" "$TMP/bg-core.log"
cp "$TMP/app.log" "$TMP/bg-app.log"
mkdir -p "$TMP/bg-deadline" "$TMP/bg-term" "$TMP/bg-early/usertemp"

# Trees that still run at the deadline, 2× the budget, are ended, with KILL when they ignore TERM, and the run fails.
(
  trap - EXIT INT TERM
  hang="$hang_deadline"
  start=$SECONDS
  rc=0
  env -u XDG_CONFIG_HOME TMPDIR="$BG_HOME/Library/tmp" STUB_OUT="$TMP/bg-deadline" STUB_RESIST="$hang" \
    HOME="$BG_HOME" STUB_CORE_LOG="$TMP/bg-core.log" STUB_APP_LOG="$TMP/bg-app.log" PATH="$TMP/bin:$PATH" \
    bash "$TMP/client/scripts/live-tests.sh" --budget 1 >"$TMP/bg-deadline/out" 2>&1 </dev/null &
  tester=$!
  echo "$tester" >"$TMP/bg-deadline.pid"
  for _ in $(seq 500); do
    if ! kill -0 "$tester" 2>/dev/null; then break; fi
    sleep 0.03
  done
  if kill -0 "$tester" 2>/dev/null; then
    kill -TERM "$tester" 2>/dev/null || true
    pkill -KILL -f "sleep $hang\.4" || true
    wait "$tester" || true
    fail "the runner still waits 15 s into a 2 s deadline: it waited on its trees, not the clock: $(cat "$TMP/bg-deadline/out")"
  fi
  wait "$tester" || rc=$?
  rm -f "$TMP/bg-deadline.pid"
  out="$(cat "$TMP/bg-deadline/out")"
  [[ "$rc" == 1 ]] || fail "a run past its deadline exited $rc, not 1: $out"
  says "a tree still ran after 2s beside its queueing for a GPU slot (2× the 1s budget); ended them all"
  left="$(pgrep -lf "sleep $hang\.4" || true)"
  if [[ -n "$left" ]]; then
    pkill -KILL -f "sleep $hang\.4" || true
    fail "a tree that ignores TERM outlived the deadline: $left"
  fi
  [[ $((SECONDS - start)) -lt 12 ]] || fail "the deadline took $((SECONDS - start)) s to end a 2 s run"
) >"$TMP/bg-deadline.log" 2>&1 </dev/null &
bg_pids+=("$!")
bg_names+=("bg-deadline")

# A tree that queues for a GPU slot past the deadline is left to run. The deadline leaves a busy Mac seconds to start it in.
sed 's/finished in [0-9.]*s/finished in 0.50s/' "$TMP/core.log" >"$TMP/bg-queue-core.log"
sed 's/finished in [0-9.]*s/finished in 0.50s/' "$TMP/app.log" >"$TMP/bg-queue-app.log"
cp "$TMP/opencode.log" "$TMP/bg-queue-opencode.log"
mkdir -p "$TMP/bg-queue"
(
  trap - EXIT INT TERM
  rc=0
  env -u XDG_CONFIG_HOME STUB_OUT="$TMP/bg-queue" STUB_QUEUE=7 HOME="$BG_HOME" STUB_CORE_LOG="$TMP/bg-queue-core.log" \
    STUB_OPENCODE_LOG="$TMP/bg-queue-opencode.log" STUB_APP_LOG="$TMP/bg-queue-app.log" PATH="$TMP/bin:$PATH" \
    bash "$TMP/client/scripts/live-tests.sh" --budget 3 >"$TMP/bg-queue/out" 2>&1 </dev/null || rc=$?
  [[ "$rc" == 0 ]] || fail "a run that queued 7 s with a deadline of 6 s exited $rc: $(cat "$TMP/bg-queue/out")"
) >"$TMP/bg-queue.log" 2>&1 </dev/null &
bg_pids+=("$!")
bg_names+=("bg-queue")

# A TERM to the runner ends the trees' process groups and waits for them before it exits.
(
  trap - EXIT INT TERM
  hang="$hang_term"
  env -u XDG_CONFIG_HOME STUB_OUT="$TMP/bg-term" STUB_HANG="$hang" HOME="$BG_HOME" STUB_CORE_LOG="$TMP/bg-core.log" \
    STUB_APP_LOG="$TMP/bg-app.log" PATH="$TMP/bin:$PATH" bash "$TMP/client/scripts/live-tests.sh" --budget 45 \
    >"$TMP/bg-term/out" 2>&1 </dev/null &
  runner=$!
  echo "$runner" >"$TMP/bg-term.pid"
  for _ in $(seq 500); do
    if [[ -f "$TMP/bg-term/args-core" && -f "$TMP/bg-term/args-app" ]]; then break; fi
    sleep 0.02
  done
  if [[ ! -f "$TMP/bg-term/args-core" || ! -f "$TMP/bg-term/args-app" ]]; then
    kill -TERM "$runner" 2>/dev/null || true
    wait "$runner" 2>/dev/null || true
    fail "the trees never started: $(cat "$TMP/bg-term/out")"
  fi
  kill -TERM "$runner"
  for _ in $(seq 500); do
    if ! kill -0 "$runner" 2>/dev/null; then break; fi
    sleep 0.02
  done
  if kill -0 "$runner" 2>/dev/null; then
    kill -KILL "$runner" 2>/dev/null || true
    pkill -f "sleep $hang\.[12]" || true
    wait "$runner" 2>/dev/null || true
    fail "the runner still waits 10 s after a TERM: its trees never ended"
  fi
  rc=0
  wait "$runner" || rc=$?
  rm -f "$TMP/bg-term.pid"
  [[ "$rc" == 130 ]] || fail "a TERM exited $rc, not 130: $(cat "$TMP/bg-term/out")"
  left="$(pgrep -lf "sleep $hang\.[12]" || true)"
  if [[ -n "$left" ]]; then
    pkill -f "sleep $hang\.[12]" || true
    fail "a tree outlived the TERM: $left"
  fi
) >"$TMP/bg-term.log" 2>&1 </dev/null &
bg_pids+=("$!")
bg_names+=("bg-term")

# A TERM that lands while the workers are still before their setpgrp (not yet group leaders) ends them too, and the
# run's folder, with its copy of Codex's sign-in, goes.
(
  trap - EXIT INT TERM
  hang="$hang_early"
  env -u XDG_CONFIG_HOME STUB_OUT="$TMP/bg-early" STUB_NO_SETPGRP="$hang" STUB_TEMP="$TMP/bg-early/usertemp" \
    HOME="$BG_HOME" STUB_CORE_LOG="$TMP/bg-core.log" STUB_APP_LOG="$TMP/bg-app.log" PATH="$TMP/bin:$PATH" \
    bash "$TMP/client/scripts/live-tests.sh" --budget 45 >"$TMP/bg-early/out" 2>&1 </dev/null &
  runner=$!
  echo "$runner" >"$TMP/bg-early.pid"
  for _ in $(seq 500); do
    if [[ "$(ls "$TMP/bg-early" | grep -c '^early-[0-9]')" == 3 ]]; then break; fi
    sleep 0.02
  done
  if [[ "$(ls "$TMP/bg-early" | grep -c '^early-[0-9]')" != 3 ]]; then
    kill -TERM "$runner" 2>/dev/null || true
    wait "$runner" 2>/dev/null || true
    fail "the workers never started: $(cat "$TMP/bg-early/out")"
  fi
  early_run="$(cat "$TMP/bg-early/early-run")"
  [[ -s "$early_run/codex-auth.json" ]] || fail "no Codex sign-in copy in $early_run"
  kill -TERM "$runner"
  for _ in $(seq 500); do
    if ! kill -0 "$runner" 2>/dev/null; then break; fi
    sleep 0.02
  done
  if kill -0 "$runner" 2>/dev/null; then
    kill -KILL "$runner" 2>/dev/null || true
    pkill -f "sleep $hang\.3" || true
    wait "$runner" 2>/dev/null || true
    fail "the runner still waits 10 s after a TERM: workers caught before their setpgrp never ended"
  fi
  rc=0
  wait "$runner" || rc=$?
  rm -f "$TMP/bg-early.pid"
  [[ "$rc" == 130 ]] || fail "a TERM before setpgrp exited $rc, not 130: $(cat "$TMP/bg-early/out")"
  left="$(pgrep -lf "sleep $hang\.3" || true)"
  if [[ -n "$left" ]]; then
    pkill -f "sleep $hang\.3" || true
    fail "a worker caught before its setpgrp outlived the TERM: $left"
  fi
  [[ ! -e "$early_run" ]] || fail "the run's folder and its Codex sign-in copy stayed: $(ls -A "$early_run")"
) >"$TMP/bg-early.log" 2>&1 </dev/null &
bg_pids+=("$!")
bg_names+=("bg-early")

canned 18 1 44.99
expect_exit 0
# The inherited TMPDIR (inside ~/Library) is never used: the trees see the user's temp dir, and nothing landed there.
user_temp="$(cd "$(/usr/bin/getconf DARWIN_USER_TEMP_DIR)" && pwd -P)"
[[ "$(cat "$TMP/tmpdir-core")" == "$user_temp" && "$(cat "$TMP/tmpdir-app")" == "$user_temp" ]] \
  || fail "the trees saw TMPDIR $(cat "$TMP/tmpdir-core"), not $user_temp"
[[ -z "$(ls -A "$HOME_DIR/Library/tmp")" ]] || fail "the run wrote into the inherited TMPDIR: $(ls -A "$HOME_DIR/Library/tmp")"
says "the slowest tree finished in 44.99s (budget 45s)"
says "passed: 18 integration, 2 of OpenCode's, 1 live"
says "claude 17 ran, 0 skipped; agy 2 ran, 0 skipped; codex 2 ran, 0 skipped; opencode 2 ran, 1 skipped"
says "opencode 9.9 /opt/bin/opencode"
says "claude claude 9.9"
says "agy agy 9.9"
says "codex codex-cli 9.9"
ran_tests
[[ "$(cat "$TMP/args-app")" == "app live:: -- --ignored --nocapture" ]] || fail "app-tests.sh got $(cat "$TMP/args-app")"
[[ "$(cat "$TMP/args-core")" == *"--test integration -- --ignored --nocapture --skip opencode_" ]] || fail "cargo got $(cat "$TMP/args-core")"
[[ "$(cat "$TMP/args-opencode")" == *"--test-threads 4 --skip claude_ --skip agy_ --skip codex_" ]] || fail "cargo got $(cat "$TMP/args-opencode")"
for tree in core opencode app; do
  want="$(printf 'token=%s\nauth=%s\nfile_store=1\ncodex_auth=set\nopencode_key=%s' "$TOKEN" "$AUTH" "$OPENCODE_KEY")"
  [[ "$(cat "$TMP/env-$tree")" == "$want" ]] || fail "the $tree tree saw $(cat "$TMP/env-$tree"), not only the sign-ins"
  copy="$(cat "$TMP/codex-$tree")"
  [[ "$copy" == *'"access_token": "codex-access"'* && "$copy" == *'"refresh_token": ""'* ]] \
    || fail "the $tree tree's Codex sign-in is not the access token alone: $copy"
  [[ "$copy" != *codex-refresh-secret* && "$copy" != *2020-01-01* && "$(tail -1 <<<"$copy")" == 600 ]] \
    || fail "the $tree tree's Codex sign-in kept the refresh token or its date, or is not mode 600: $copy"
done
[[ "$(cat "$CODEX_AUTH")" == "$CODEX_SIGNED_IN" ]] || fail "the user's own Codex sign-in changed: $(cat "$CODEX_AUTH")"

# No Codex sign-in: the Codex tests skip, the others run, and the skips are counted apart from the runs.
rm "$CODEX_AUTH"
CODEX=skipped CODEX_WHY=": no Codex sign-in" canned 18 1 12.00
expect_exit 0
says "the Codex tests skip"
says "codex 0 ran, 2 skipped"
[[ "$(sed -n 4p "$TMP/env-core")" == "codex_auth=" && ! -e "$TMP/codex-core" ]] || fail "a Codex sign-in reached a tree: $(cat "$TMP/env-core")"

# A filter naming Codex with no Codex sign-in ran no Codex test: that fails, never passing on its skips.
FILTER=codex expect_exit 1
says "codex ran no test (2 skipped) though the run targets it: codex"
signed_in

# Signed in, a run whose Codex tests all skipped fails, though every test passed.
expect_exit 1
says "codex ran no test (2 skipped) though the run targets it: (no filter)"
canned 18 1 12.00
FILTER=codex_ expect_exit 0
says "codex 2 ran, 0 skipped"

# With no opencode to run its tests all skip, which only a filter that names them fails on; with one, tests that are gone
# fail the run, though the one on a real model still says that it skips.
OPENCODE=skipped canned 18 1 12.00
expect_exit 0
says "opencode 0 ran, 3 skipped"
FILTER=opencode expect_exit 1
says "opencode ran no test (3 skipped) though the run targets it: opencode"
OPENCODE=gone canned 18 1 12.00
expect_exit 1
says "opencode ran no test (1 skipped) though the run targets it: (no filter)"
canned 18 1 12.00

# An OpenCode test that fails fails the run.
expect_exit 101 STUB_OPENCODE_RC=101

# An integration test declared outside live! prints no ccm-live-test line, so its provider is unknown.
UNTALLIED=1 canned 18 1 12.00
expect_exit 1
says "20 integration tests passed but 19 printed a ccm-live-test line: declare each with live!"

canned 18 1 45.00
expect_exit 1
says "over budget: 45.00s >= 45s"

# A walk that queued 20 s behind another checkout's run: that comes off, and what is left is held to the budget.
queued() {
  canned 18 1 "$1"
  sed -i '' '/Running tests\/live/a\
ccm-gpu-slot: live-claude asks 1798700000.000 -\
ccm-gpu-slot: live-claude holds 1798700020.000\
ccm-gpu-slot: live-claude frees 1798700050.000
' "$TMP/app.log"
  sed -i '' 's/finished in [0-9.]*s/finished in 12.00s/' "$TMP/core.log"
}
queued 64.99
expect_exit 0
says "the slowest tree ran 44.99s (budget 45s): it finished in 64.99s, 20.00s of them queueing for a GPU slot"
queued 65.00
expect_exit 1
says "over budget: 45.00s >= 45s"

canned 18 1 ""
expect_exit 1
says "no cargo test printed a finished in"

canned 18 0 3.10
expect_exit 1
says "a tree passed no test"

canned 0 1 3.10
expect_exit 1
says "a tree passed no test"

# A filter goes to both trees, and may match only one of them.
OPENCODE=unnamed canned 1 0 3.10
FILTER=background expect_exit 0
[[ "$(cat "$TMP/args-app")" == "app background -- --ignored --nocapture" ]] || fail "app-tests.sh got $(cat "$TMP/args-app")"
[[ "$(cat "$TMP/args-core")" == *"--ignored --nocapture --skip opencode_ background" ]] || fail "cargo got $(cat "$TMP/args-core")"

# A walk that panics keeps cargo's exit code and is not described as a filter that matched nothing or a slow run.
canned 18 0 50.00 1
expect_exit 101 STUB_APP_RC=101
says_not "passed no test"
says_not "over budget"
canned 17 1 12.00
expect_exit 101 STUB_CORE_RC=101

# A process group a test ran that is still alive once both trees end: this test's own.
canned 18 1 12.00
own_group="$(ps -o pgid= -p $$ | tr -d ' ')"
expect_exit 1 STUB_GROUP="$own_group"
says "processes outlived the tests"
# A walk that failed after its CLI went live noted the group as it ran: still checked, the walk's exit code kept.
expect_exit 101 STUB_APP_GROUP="$own_group" STUB_APP_RC=101
says "processes outlived the tests"

# What ends a moment after the tests is none.
expect_exit 0 STUB_BRIEF=0.7 CCM_LIVE_LEAK_WAIT_TRIES=400

# What holds a file of the run is seen though it leads a group no test recorded: the service and the shim of a test that was
# killed are ended, and what is neither is named as still there.
expect_exit 1 STUB_SERVICE="$hang_service"
says "processes outlived the tests"
for left in opencode "ccm _shim" other; do says "/opt/bin/$left $hang_service"; done
for left in opencode ccm; do ! kill -0 "$(cat "$TMP/pid-$left")" 2>/dev/null || fail "the runner left $left running"; done
kill -0 "$(cat "$TMP/pid-other")" || fail "the runner ended a process it does not know"
out="${out#*these still run, end them by hand:}"
says "/opt/bin/other $hang_service"
says_not "/opt/bin/opencode"
says_not "/opt/bin/ccm"

# A user temp dir inside the user's own folders stops the run before anything is written or run.
expect_exit 2 STUB_TEMP="$HOME_DIR/Library/tmp"
says "is under $HOME_DIR/Library, the user's own"
ran_no_tests
[[ -z "$(ls -A "$HOME_DIR/Library/tmp")" ]] || fail "the refused run wrote into ~/Library: $(ls -A "$HOME_DIR/Library/tmp")"

rm "$HOME_DIR/.claude-code-oauth-token"
expect_exit 2
says "claude setup-token"
ran_no_tests

signed_in
rm "$AUTH/antigravity-cli/antigravity-oauth-token"
expect_exit 2
says "real-agy.sh login"
ran_no_tests
signed_in

rc=0
bash "$TMP/client/scripts/live-tests.sh" live:: >"$TMP/out" 2>&1 </dev/null || rc=$?
[[ "$rc" == 64 ]] || fail "no --budget exited $rc: $(cat "$TMP/out")"

bg_failed=0
for i in "${!bg_pids[@]}"; do
  if ! wait "${bg_pids[$i]}"; then
    cat "$TMP/${bg_names[$i]}.log" >&2
    bg_failed=1
  fi
done
[[ "$bg_failed" -eq 0 ]] || fail "background deadline/signal test(s) failed (above)"

echo "live_tests_test: ok"
