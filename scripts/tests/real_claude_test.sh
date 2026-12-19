#!/usr/bin/env bash
# scripts/real-claude.sh against a fixture HOME and a stub `claude`, under this bash and again under /bin/bash (macOS's
# 3.2) where it differs, each run in a process group of its own that it must leave empty: a process left behind would
# hold this output open.
set -euo pipefail

if [[ -z "${REAL_CLAUDE_TEST_INNER:-}" ]]; then
  shells=("$BASH")
  if [[ -x /bin/bash && "$(/bin/bash -c 'echo "$BASH_VERSION"')" != "$BASH_VERSION" ]]; then shells+=(/bin/bash); fi
  outer_tmp="$(mktemp -d)"
  runs=()
  cleanup_outer() {
    local r
    for r in "${runs[@]+"${runs[@]}"}"; do kill -- "-$r" 2>/dev/null || true; done
    rm -rf "$outer_tmp"
  }
  trap 'cleanup_outer; exit 1' INT TERM HUP
  trap cleanup_outer EXIT
  i=0
  for sh in "${shells[@]}"; do
    REAL_CLAUDE_TEST_INNER=1 perl -e 'setpgrp(0, 0) or die "setpgrp: $!"; exec @ARGV' "$sh" "$0" >"$outer_tmp/$i.log" 2>&1 &
    runs+=("$!")
    i=$((i + 1))
  done
  failed=0
  i=0
  while [[ $i -lt ${#shells[@]} ]]; do
    sh="${shells[$i]}"
    run="${runs[$i]}"
    rc=0
    wait "$run" || rc=$?
    left=""
    for _ in $(seq 40); do left="$(pgrep -g "$run" || true)"; [[ -n "$left" ]] || break; sleep 0.05; done
    cat "$outer_tmp/$i.log"
    [[ -z "$left" ]] || ps -o pid=,ppid=,command= -p "$(echo "$left" | paste -sd, -)" >&2 || true
    kill -- "-$run" 2>/dev/null || true
    if [[ $rc != 0 ]]; then
      echo "real_claude_test: failed under $sh (above)" >&2
      failed=1
    elif [[ -n "$left" ]]; then
      echo "real_claude_test: under $sh the tests left the processes above running" >&2
      failed=1
    fi
    i=$((i + 1))
  done
  [[ $failed == 0 ]] || exit 1
  exit 0
fi

SCRIPTS="$(cd "$(dirname "$0")/.." && pwd)"
LANE="$SCRIPTS/real-claude.sh"
CHECKOUT="$(cd "$(dirname "$0")/../.." && pwd)"
TMPS=()
SLEEPERS=()

for v in $(compgen -e); do
  if [[ "$v" == CLAUDE* ]]; then unset "$v"; fi
done
unset XDG_CONFIG_HOME
BASE_PATH="$PATH"

cleanup() {
  local d p
  for p in "${SLEEPERS[@]+"${SLEEPERS[@]}"}"; do kill "$p" 2>/dev/null && wait "$p" 2>/dev/null || true; done
  for d in "${TMPS[@]+"${TMPS[@]}"}"; do rm -rf "$d"; done
}

fail() { printf 'FAIL %s: %s\n' "${FUNCNAME[1]}" "$*" >&2; exit 1; }

# Fresh HOME with a logged-in agents' sandbox and a stub `claude` whose `auth status` names an account.
fixture() {
  HOME="$(mktemp -d)"
  TMPS+=("$HOME")
  export HOME
  SB="$HOME/.config/claude-code-manager/agents/claude"
  HOLDER="$HOME/.config/claude-code-manager/agents/holder"
  mkdir -p "$SB/projects/-x" "$HOME/bin"
  echo '{"stub-in":1}' >"$SB/.claude.json"
  echo '{}' >"$SB/projects/-x/s.jsonl"
  cat >"$HOME/bin/claude" <<'STUB'
#!/usr/bin/env bash
case "$1 $2" in
  "auth status")
    if grep -q stub-in "$CLAUDE_CONFIG_DIR/.claude.json" 2>/dev/null; then
      echo '{"loggedIn": true, "email": "someone@example.com", "orgName": "Org of someone"}'
    else
      echo '{"loggedIn": false}'; exit 1
    fi ;;
  *) exit 9 ;;
esac
STUB
  chmod +x "$HOME/bin/claude"
  PATH="$HOME/bin:$BASE_PATH"
}

# A process that stays alive until cleanup, standing in for a claimer.
sleeper() {
  sleep 600 &
  SLEEPERS+=($!)
  SLEEPER=$!
}

started() { ps -o lstart= -p "$1" | sed 's/^ *//'; }

# A holder file as a claim by `checkout` from the live process `pid` writes it.
held_by() { printf '%s\n%s\n%s\n' "$1" "$2" "$(started "$2")" >"$HOLDER"; }

# A copy of the scripts at another path: another worktree, as far as the claim can tell.
worktree() {
  local dir="$HOME/wt-$1"
  mkdir -p "$dir/scripts"
  cp "$LANE" "$SCRIPTS/sandbox-lib.sh" "$SCRIPTS/lane-lib.sh" "$SCRIPTS/claude-tap" "$dir/scripts/"
  printf '%s\n' "$dir"
}

path_follows_xdg_then_home() {
  fixture
  [[ "$("$LANE" path)" == "$SB" ]] || fail "home: $("$LANE" path)"
  [[ "$(XDG_CONFIG_HOME=/x "$LANE" path)" == /x/claude-code-manager/agents/claude ]] || fail "xdg"
  echo "ok path_follows_xdg_then_home"
}

claim_names_the_worktree_and_sets_haiku() {
  fixture
  echo '{"model": "opus", "theme": "dark"}' >"$SB/settings.json"
  sleeper
  "$LANE" claim --pid "$SLEEPER" 2>/dev/null || fail "claim"
  [[ "$(cat "$HOLDER")" == "$CHECKOUT"$'\n'"$SLEEPER"$'\n'"$(started "$SLEEPER")" ]] || fail "holder: $(cat "$HOLDER")"
  python3 -I -c 'import json, sys; d = json.load(open(sys.argv[1])); assert d == {"model": "haiku"}, d' "$SB/settings.json" ||
    fail "settings"
  grep -q stub-in "$SB/.claude.json" || fail "login touched"
  [[ "$("$LANE" status)" == *"holder=$CHECKOUT"* ]] || fail "status: $("$LANE" status)"
  "$LANE" claim --pid "$SLEEPER" 2>/dev/null || fail "a second claim by the holder"
  echo "ok claim_names_the_worktree_and_sets_haiku"
}

claim_refuses_a_live_holder() {
  fixture
  sleeper
  held_by /some/other/worktree "$SLEEPER"
  local rc=0 err
  err="$("$LANE" claim 2>&1)" || rc=$?
  [[ $rc == 2 ]] || fail "exit $rc"
  [[ "$err" == *"/some/other/worktree"* ]] || fail "names no holder: $err"
  [[ "$(sed -n 1p "$HOLDER")" == /some/other/worktree ]] || fail "holder changed"
  [[ ! -e "$SB/settings.json" ]] || fail "wrote settings while refused"
  rc=0
  "$LANE" reset 2>/dev/null || rc=$?
  [[ $rc == 2 && -e "$SB/projects/-x/s.jsonl" ]] || fail "reset under another holder: exit $rc"
  echo "ok claim_refuses_a_live_holder"
}

claim_takes_a_stale_holder() {
  fixture
  printf '/some/other/worktree\n999999\n' >"$HOLDER"
  [[ "$("$LANE" status)" == *"holder=free (stale claim by /some/other/worktree)"* ]] || fail "status: $("$LANE" status)"
  [[ "$("$LANE" holder)" == "free (stale claim by /some/other/worktree)" ]] || fail "holder: $("$LANE" holder)"
  sleeper
  "$LANE" claim --pid "$SLEEPER" 2>/dev/null || fail "claim"
  [[ "$(sed -n 1p "$HOLDER")" == "$CHECKOUT" ]] || fail "holder: $(cat "$HOLDER")"
  echo "ok claim_takes_a_stale_holder"
}

a_reused_pid_is_no_claimer() {
  fixture
  sleeper
  printf '/some/other/worktree\n%s\nMon Jan  1 00:00:00 2001\n' "$SLEEPER" >"$HOLDER"
  "$LANE" claim 2>/dev/null || fail "a live pid with another start time held it"
  echo "ok a_reused_pid_is_no_claimer"
}

one_of_many_claimers_wins() {
  fixture
  local i rc wins=0 pids=() dirs=() claimers=()
  for i in 1 2 3 4 5 6 7 8; do
    sleeper
    dirs+=("$(worktree "$i")")
    pids+=("$SLEEPER")
  done
  for i in 0 1 2 3 4 5 6 7; do
    (rc=0; "${dirs[$i]}/scripts/real-claude.sh" claim --pid "${pids[$i]}" 2>/dev/null || rc=$?; echo "$rc" >"$HOME/rc-$i") &
    claimers+=($!)
  done
  wait "${claimers[@]}"
  for i in 0 1 2 3 4 5 6 7; do
    rc="$(cat "$HOME/rc-$i")"
    if [[ "$rc" == 0 ]]; then ((++wins)); elif [[ "$rc" != 2 ]]; then fail "claimer $i exited $rc"; fi
  done
  [[ $wins == 1 ]] || fail "$wins claimers won"
  echo "ok one_of_many_claimers_wins"
}

a_dead_holders_lock_is_broken_at_once() {
  fixture
  # A holder that took the lock and ended without unlocking: the file stays, its flock went with it.
  bash -c 'source "$1"; lock "$2"; exit 0' _ "$SCRIPTS/sandbox-lib.sh" "$HOLDER.lock"
  [[ -f "$HOLDER.lock" ]] || fail "no lock file was left to test with"
  sleeper
  "$LANE" claim --pid "$SLEEPER" 2>/dev/null || fail "claim behind a dead holder's lock"
  echo "ok a_dead_holders_lock_is_broken_at_once"
}

a_live_holders_lock_waits() {
  fixture
  # exec, so $! is the process holding the lock under every bash (3.2 runs a last command as a child it cannot kill).
  bash -c 'source "$1"; lock "$2"; : >"$3"; exec sleep 600' _ "$SCRIPTS/sandbox-lib.sh" "$HOLDER.lock" "$HOME/held" \
    </dev/null >/dev/null 2>&1 &
  SLEEPERS+=($!)
  for _ in $(seq 200); do [[ -e "$HOME/held" ]] && break; sleep 0.05; done
  [[ -e "$HOME/held" ]] || fail "the holder never took the lock"
  sleeper
  local start rc=0
  start=$SECONDS
  SANDBOX_LOCK_WAIT=1 "$LANE" claim --pid "$SLEEPER" 2>/dev/null || rc=$?
  [[ $rc != 0 && $((SECONDS - start)) -ge 1 ]] || fail "claimed past a live lock (exit $rc after $((SECONDS - start))s)"
  echo "ok a_live_holders_lock_waits"
}

release_idle_keeps_a_running_claimer() {
  fixture
  sleeper
  "$LANE" claim --pid "$SLEEPER" 2>/dev/null
  "$LANE" release --idle 2>/dev/null
  [[ -e "$HOLDER" ]] || fail "released while its claimer runs"
  kill "$SLEEPER"
  wait "$SLEEPER" 2>/dev/null || true
  "$LANE" release --idle 2>/dev/null
  [[ ! -e "$HOLDER" ]] || fail "kept after its claimer ended"
  echo "ok release_idle_keeps_a_running_claimer"
}

release_only_by_the_holder() {
  fixture
  printf '/some/other/worktree\n999999\n' >"$HOLDER"
  "$LANE" release 2>/dev/null
  [[ -e "$HOLDER" ]] || fail "released someone else's claim"
  sleeper
  "$LANE" claim --pid "$SLEEPER" 2>/dev/null
  "$LANE" release 2>/dev/null
  [[ ! -e "$HOLDER" ]] || fail "release kept the claim"
  [[ "$("$LANE" status)" == *"holder=free"* ]] || fail "status"
  echo "ok release_only_by_the_holder"
}

reset_empties_projects_and_keeps_the_login() {
  fixture
  echo '{"model": "haiku"}' >"$SB/settings.json"
  "$LANE" reset 2>/dev/null || fail "reset"
  [[ -d "$SB/projects" && -z "$(ls -A "$SB/projects")" ]] || fail "projects: $(ls -A "$SB/projects")"
  grep -q stub-in "$SB/.claude.json" || fail "login gone"
  [[ -f "$SB/settings.json" ]] || fail "settings gone"
  echo "ok reset_empties_projects_and_keeps_the_login"
}

status_reads_the_login_and_prints_no_account() {
  fixture
  local out
  out="$("$LANE" status)"
  [[ "$out" == *"login=yes"* ]] || fail "logged in: $out"
  [[ "$out" != *someone* && "$out" != *Org* ]] || fail "printed the account: $out"
  rm "$SB/.claude.json"
  [[ "$("$LANE" status)" == *"login=no"* ]] || fail "logged out"
  echo "ok status_reads_the_login_and_prints_no_account"
}

# The fixture HOME's .claude stands in for the real ~/.claude; the agents' sandbox is replaced by a link to it, into it
# or around it (also dangling, into a folder claude would create), and every command that writes, deletes or runs
# claude there refuses and leaves it as it was.
refuses_a_sandbox_linked_to_the_real_root() {
  local real target rc out
  for target in root inside parent dangling; do
    fixture
    real="$HOME/.claude"
    mkdir -p "$real/projects/-y"
    echo '{"model": "opus"}' >"$real/settings.json"
    echo '{}' >"$real/projects/-y/s.jsonl"
    echo '{"stub-in":1}' >"$real/.claude.json"
    rm -rf "$SB"
    case "$target" in
      root) ln -s "$real" "$SB" ;;
      inside) mkdir -p "$real/lane" && ln -s "$real/lane" "$SB" ;;
      parent) ln -s "$HOME" "$SB" ;;
      dangling) ln -s "$real/not-yet" "$SB" ;;
    esac
    sleeper
    rc=0
    out="$("$LANE" claim --pid "$SLEEPER" 2>&1)" || rc=$?
    [[ $rc == 1 && "$out" == *"contains the real ~/.claude"* ]] || fail "$target: claim exit $rc: $out"
    [[ ! -e "$HOLDER" ]] || fail "$target: claimed"
    rc=0
    out="$("$LANE" status 2>&1)" || rc=$?
    [[ $rc == 1 && "$out" != *login=* ]] || fail "$target: status exit $rc: $out"
    rc=0
    "$LANE" reset 2>/dev/null || rc=$?
    [[ $rc == 1 ]] || fail "$target: reset exit $rc"
    [[ "$(cat "$real/settings.json")" == '{"model": "opus"}' ]] || fail "$target: wrote the real settings.json"
    [[ -e "$real/projects/-y/s.jsonl" && ! -e "$real/not-yet" ]] || fail "$target: touched the real root: $(ls -A "$real")"
  done
  echo "ok refuses_a_sandbox_linked_to_the_real_root"
}

claim_needs_the_sandbox() {
  fixture
  rm -rf "$SB"
  if "$LANE" claim 2>/dev/null; then fail "claimed a missing sandbox"; fi
  [[ ! -e "$SB" ]] || fail "made the sandbox"
  echo "ok claim_needs_the_sandbox"
}

run_tmp="$(mktemp -d)"
trap 'rm -rf "$run_tmp"' EXIT
tests=(
  path_follows_xdg_then_home
  claim_names_the_worktree_and_sets_haiku
  claim_refuses_a_live_holder
  claim_takes_a_stale_holder
  a_reused_pid_is_no_claimer
  one_of_many_claimers_wins
  a_dead_holders_lock_is_broken_at_once
  a_live_holders_lock_waits
  release_idle_keeps_a_running_claimer
  release_only_by_the_holder
  reset_empties_projects_and_keeps_the_login
  status_reads_the_login_and_prints_no_account
  refuses_a_sandbox_linked_to_the_real_root
  claim_needs_the_sandbox
)
pids=()
for t in "${tests[@]}"; do
  (trap 'rc=$?; cleanup; exit $rc' EXIT; "$t") >"$run_tmp/$t.log" 2>&1 </dev/null &
  pids+=("$!")
done
failed=0
i=0
while [[ $i -lt ${#tests[@]} ]]; do
  t="${tests[$i]}"
  if ! wait "${pids[$i]}"; then
    cat "$run_tmp/$t.log" >&2
    failed=1
  else
    cat "$run_tmp/$t.log"
  fi
  i=$((i + 1))
done
[[ $failed == 0 ]] || exit 1
echo "all ok"
