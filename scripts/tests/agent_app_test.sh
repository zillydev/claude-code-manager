#!/usr/bin/env bash
# scripts/agent-app.sh's guards and lane releases, run from a scratch checkout (its own state dir) with stub
# `claude` and `cargo`, so no copy starts.
set -euo pipefail

SCRIPTS="$(cd "$(dirname "$0")/.." && pwd)"
TMPS=()
SLEEPERS=()

for v in $(compgen -e); do
  if [[ "$v" == CLAUDE* || "$v" == CM_* || "$v" == CCM_* ]]; then unset "$v"; fi
done
unset XDG_CONFIG_HOME
BASE_PATH="$PATH"

cleanup() {
  local d p
  for p in "${SLEEPERS[@]+"${SLEEPERS[@]}"}"; do kill "$p" 2>/dev/null || true; done
  for d in "${TMPS[@]+"${TMPS[@]}"}"; do rm -rf "$d"; done
}

fail() { printf 'FAIL %s: %s\n' "${FUNCNAME[1]}" "$*" >&2; exit 1; }

sleeper() {
  sleep 600 &
  SLEEPERS+=($!)
  SLEEPER=$!
}

# A checkout holding only the scripts, a logged-in agents' sandbox, and a `cargo` that fails the build.
fixture() {
  HOME="$(mktemp -d)"
  TMPS+=("$HOME")
  export HOME
  CO="$HOME/checkout"
  APP="$CO/scripts/agent-app.sh"
  SB="$HOME/.config/claude-code-manager/agents/claude"
  HOLDER="$HOME/.config/claude-code-manager/agents/holder"
  AGY_HOME="$HOME/.config/claude-code-manager/agents/agy-home"
  AGY_HOLDER="$HOME/.config/claude-code-manager/agents/agy-holder"
  STATE="/tmp/ccm-agent-$(printf %s "$CO" | shasum | cut -c1-8)"
  TMPS+=("$STATE")
  mkdir -p "$CO/scripts" "$CO/target" "$CO/crates/app/frontend/node_modules/.bin" "$SB" "$AGY_HOME/.gemini/antigravity-cli" "$HOME/bin"
  cp "$SCRIPTS/agent-app.sh" "$SCRIPTS/real-claude.sh" "$SCRIPTS/real-agy.sh" "$SCRIPTS/lane-lib.sh" "$SCRIPTS/sandbox-lib.sh" "$SCRIPTS/guided.sh" "$CO/scripts/"
  printf '#!/bin/sh\n' >"$CO/crates/app/frontend/node_modules/.bin/vite"
  printf '#!/bin/sh\necho "{\\"loggedIn\\": true}"\n' >"$HOME/bin/claude"
  printf '#!/bin/sh\necho "Available models:"\n' >"$HOME/bin/agy"
  printf '#!/bin/sh\nexit 1\n' >"$HOME/bin/cargo"
  chmod +x "$CO/crates/app/frontend/node_modules/.bin/vite" "$HOME/bin/claude" "$HOME/bin/agy" "$HOME/bin/cargo"
  PATH="$HOME/bin:$BASE_PATH"
}

exit_of() {
  local rc=0
  "$@" >/dev/null 2>&1 || rc=$?
  echo "$rc"
}

claude_bin_is_the_stand_in_only() {
  fixture
  [[ "$(CM_CLAUDE_BIN=/bin/echo exit_of "$APP" start)" == 3 ]] || fail "another program"
  printf '#!/bin/sh\n' >"$CO/scripts/claude-tap"
  chmod +x "$CO/scripts/claude-tap"
  [[ "$(CM_CLAUDE_BIN="$CO/scripts/claude-tap" CM_TAP_BIN=/bin/echo exit_of "$APP" start --sandbox "$HOME/sb")" == 3 ]] ||
    fail "the tap without the lane"
  printf '#!/bin/sh\n' >"$CO/scripts/fake-claude"
  chmod +x "$CO/scripts/fake-claude"
  [[ "$(CM_CLAUDE_BIN="$CO/scripts/fake-claude" exit_of "$APP" start --sandbox "$HOME/sb")" == 1 ]] ||
    fail "the stand-in was not taken up to the build"
  echo "ok claude_bin_is_the_stand_in_only"
}

flags_that_contradict_or_reach_a_login_are_refused() {
  fixture
  local base="$HOME/.config/claude-code-manager"
  [[ "$(exit_of "$APP" start --tap)" == 3 ]] || fail "--tap alone"
  [[ "$(exit_of "$APP" start --real-claude --sandbox "$HOME/sb")" == 3 ]] || fail "--real-claude with --sandbox"
  [[ "$(exit_of "$APP" start --real-agy --agy-sandbox "$HOME/agy")" == 3 ]] || fail "--real-agy with --agy-sandbox"
  [[ "$(exit_of "$APP" start --real-agy --agy-home "$HOME/h")" == 3 ]] || fail "--real-agy with --agy-home"
  [[ "$(exit_of "$APP" start --agy-home "$AGY_HOME")" == 3 ]] || fail "the agents' agy home"
  [[ "$(exit_of "$APP" start --sandbox "$SB")" == 3 ]] || fail "the agents' sandbox"
  [[ "$(exit_of "$APP" start --sandbox "$base/guided/claude")" == 3 ]] || fail "the guided sandbox"
  [[ "$(exit_of "$APP" start --sandbox "$base")" == 3 ]] || fail "around both"
  [[ "$(exit_of "$APP" start --agy-sandbox "$base/guided/agy")" == 3 ]] || fail "the guided Agy root"
  [[ "$(exit_of "$APP" start --agy-home "$base/guided")" == 3 ]] || fail "a home on the guided sandbox"
  ln -s "$SB" "$HOME/link"
  [[ "$(exit_of "$APP" start --sandbox "$HOME/link")" == 3 ]] || fail "a link to the agents' sandbox"
  [[ ! -e "$HOLDER" && ! -e "$AGY_HOLDER" ]] || fail "claimed while refusing"
  echo "ok flags_that_contradict_or_reach_a_login_are_refused"
}

stop_releases_only_an_ended_claimer() {
  fixture
  printf '%s\n999999\nnever\n' "$CO" >"$HOLDER"
  "$APP" stop >/dev/null 2>&1
  [[ ! -e "$HOLDER" ]] || fail "kept a claim whose claimer ended"
  sleeper
  printf '%s\n%s\n%s\n' "$CO" "$SLEEPER" "$(ps -o lstart= -p "$SLEEPER" | sed 's/^ *//')" >"$HOLDER"
  "$APP" stop >/dev/null 2>&1
  [[ -e "$HOLDER" ]] || fail "released a recording's claim"
  echo "ok stop_releases_only_an_ended_claimer"
}

a_failed_lane_start_gives_the_claim_back() {
  fixture
  [[ "$(exit_of "$APP" restart --real-claude)" == 1 ]] || fail "the stub build did not fail"
  [[ ! -e "$HOLDER" ]] || fail "the claim outlived the failed start: $(cat "$HOLDER")"
  echo "ok a_failed_lane_start_gives_the_claim_back"
}

a_failed_agy_lane_start_gives_both_claims_back() {
  fixture
  [[ "$(exit_of "$APP" restart --real-claude --real-agy)" == 1 ]] || fail "the stub build did not fail"
  [[ ! -e "$HOLDER" && ! -e "$AGY_HOLDER" ]] || fail "a claim outlived the failed start"
  printf '#!/bin/sh\necho "Error: Please sign in to view available models."\n' >"$HOME/bin/agy"
  [[ "$(exit_of "$APP" restart --real-agy)" == 2 ]] || fail "a signed-out agy home was taken"
  [[ ! -e "$AGY_HOLDER" ]] || fail "the claim outlived the refusal"
  echo "ok a_failed_agy_lane_start_gives_both_claims_back"
}

a_failed_restart_keeps_a_running_lane_copys_claim() {
  fixture
  mkdir -p "$STATE"
  sleeper
  echo "$SLEEPER" >"$STATE/app.pid"
  echo "$SB" >"$STATE/claude-sandbox"
  printf '%s\n999999\nnever\n' "$CO" >"$HOLDER"
  [[ "$(exit_of "$APP" restart --real-claude)" == 1 ]] || fail "the stub build did not fail"
  [[ "$(sed -n 1p "$HOLDER" 2>/dev/null)" == "$CO" ]] || fail "released while the lane copy runs"
  echo "ok a_failed_restart_keeps_a_running_lane_copys_claim"
}

a_running_copy_takes_no_new_flags() {
  fixture
  mkdir -p "$STATE"
  sleeper
  echo "$SLEEPER" >"$STATE/app.pid"
  [[ "$(exit_of "$APP" start --sandbox "$HOME/sb")" == 3 ]] || fail "a sandbox for a running copy"
  [[ "$(exit_of "$APP" start --real-claude)" == 3 ]] || fail "the lane for a running copy"
  [[ "$(exit_of "$APP" start --real-agy)" == 3 ]] || fail "the agy lane for a running copy"
  [[ "$(exit_of "$APP" start)" == 0 ]] || fail "a plain start"
  [[ "$(exit_of "$APP" start --keep-state)" == 0 ]] || fail "a start keeping state"
  [[ ! -e "$HOLDER" ]] || fail "claimed for a running copy"
  echo "ok a_running_copy_takes_no_new_flags"
}

# A repo with sibling worktrees: `a` built last, `b` before it, and the checkout under test, `me`. The main
# checkout has the scripts too. `cargo` knows tauri and serde, records `clean`, and fails a build.
repo_fixture() {
  fixture
  local w
  git init -q "$HOME/repo"
  git -C "$HOME/repo" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  mkdir -p "$HOME/repo/scripts" "$HOME/repo/crates/app/frontend/node_modules/.bin"
  cp "$SCRIPTS/agent-app.sh" "$SCRIPTS/real-claude.sh" "$SCRIPTS/real-agy.sh" "$SCRIPTS/lane-lib.sh" "$SCRIPTS/sandbox-lib.sh" "$SCRIPTS/guided.sh" "$HOME/repo/scripts/"
  cp "$CO/crates/app/frontend/node_modules/.bin/vite" "$HOME/repo/crates/app/frontend/node_modules/.bin/"
  TMPS+=("/tmp/ccm-agent-$(printf %s "$HOME/repo" | shasum | cut -c1-8)")
  cat >"$HOME/bin/cargo" <<'STUB'
#!/bin/sh
case "$1" in
  metadata) echo '{"packages": [{"name": "tauri"}, {"name": "serde"}]}' ;;
  clean) echo "$*" >>"$HOME/cargo.log"; [ ! -e "$HOME/clean-fails" ] || exit 101 ;;
  *) exit 1 ;;
esac
STUB
  chmod +x "$HOME/bin/cargo"
  for w in a b me; do
    git -C "$HOME/repo" worktree add -q --detach "$HOME/repo/wt-$w"
    mkdir -p "$HOME/repo/wt-$w/scripts" "$HOME/repo/wt-$w/crates/app/frontend/node_modules/.bin"
    cp "$SCRIPTS/agent-app.sh" "$SCRIPTS/real-claude.sh" "$SCRIPTS/real-agy.sh" "$SCRIPTS/lane-lib.sh" "$SCRIPTS/sandbox-lib.sh" "$HOME/repo/wt-$w/scripts/"
    cp "$CO/crates/app/frontend/node_modules/.bin/vite" "$HOME/repo/wt-$w/crates/app/frontend/node_modules/.bin/"
  done
  for w in b a; do
    mkdir -p "$HOME/repo/wt-$w/target/debug"
    printf '#!/bin/sh\n' >"$HOME/repo/wt-$w/target/debug/claude-code-manager-app"
    chmod +x "$HOME/repo/wt-$w/target/debug/claude-code-manager-app"
    touch "$HOME/repo/wt-$w/target/debug/.cargo-lock"
    touch -t "$([[ $w == b ]] && echo 202601010000 || echo 202601020000)" "$HOME/repo/wt-$w/target/debug/claude-code-manager-app"
  done
  ME="$HOME/repo/wt-me"
  TMPS+=("/tmp/ccm-agent-$(printf %s "$ME" | shasum | cut -c1-8)")
}

the_donor_is_the_newest_build_not_building_now() {
  repo_fixture
  [[ "$("$ME/scripts/agent-app.sh" donor 2>/dev/null)" == "$(cd "$HOME/repo/wt-a" && pwd -P)" ]] || fail "not the newest"
  # cargo holds an flock on target/debug/.cargo-lock for a whole build.
  exec 8< <(python3 -I -c 'import fcntl, sys, time
f = open(sys.argv[1], "rb"); fcntl.flock(f, fcntl.LOCK_EX); print("held", flush=True); time.sleep(600)' "$HOME/repo/wt-a/target/debug/.cargo-lock")
  SLEEPERS+=($!)
  read -r _ <&8
  [[ "$("$ME/scripts/agent-app.sh" donor 2>/dev/null)" == "$(cd "$HOME/repo/wt-b" && pwd -P)" ]] || fail "took a checkout mid-build"
  echo "ok the_donor_is_the_newest_build_not_building_now"
}

# Build outputs in a's target: tauri's name a's path, serde's nothing, gone's (not in this lockfile) a's path,
# and plain's cargo's own root-output names it.
donor_outputs() {
  local build="$HOME/repo/wt-a/target/debug/build" a
  a="$(cd "$HOME/repo/wt-a" && pwd -P)"
  mkdir -p "$build/tauri-0123456789abcdef/out/lists" "$build/serde-0123456789abcdef/out" \
    "$build/gone-0123456789abcdef/out" "$build/plain-0123456789abcdef"
  printf '["%s/target/debug/build/tauri-0123456789abcdef/out/x.toml"]' "$a" >"$build/tauri-0123456789abcdef/out/lists/files"
  printf 'no paths here' >"$build/serde-0123456789abcdef/out/data"
  printf '%s/crates/x' "$a" >"$build/gone-0123456789abcdef/out/data"
  printf '%s/target/debug/build/plain-0123456789abcdef/out' "$a" >"$build/plain-0123456789abcdef/root-output"
}

a_clone_cleans_what_names_another_checkout() {
  repo_fixture
  donor_outputs
  [[ "$(exit_of "$ME/scripts/agent-app.sh" start)" == 1 ]] || fail "the stub build did not fail"
  [[ "$(cat "$HOME/cargo.log")" == "clean --target-dir $ME/target.tmp -p tauri" ]] || fail "cleaned: $(cat "$HOME/cargo.log")"
  [[ -f "$ME/target/debug/build/serde-0123456789abcdef/out/data" && ! -e "$ME/target.tmp" ]] || fail "the clone is not in place"
  echo "ok a_clone_cleans_what_names_another_checkout"
}

the_main_checkout_sees_its_worktrees_paths() {
  repo_fixture
  donor_outputs
  [[ "$(exit_of "$HOME/repo/scripts/agent-app.sh" start)" == 1 ]] || fail "the stub build did not fail"
  [[ "$(cat "$HOME/cargo.log" 2>/dev/null)" == "clean --target-dir $HOME/repo/target.tmp -p tauri" ]] ||
    fail "cleaned: $(cat "$HOME/cargo.log" 2>/dev/null)"
  echo "ok the_main_checkout_sees_its_worktrees_paths"
}

a_failed_clean_leaves_no_clone() {
  repo_fixture
  donor_outputs
  touch "$HOME/clean-fails"
  [[ "$(exit_of "$ME/scripts/agent-app.sh" start)" == 1 ]] || fail "the stub build did not fail"
  [[ ! -e "$ME/target" && ! -e "$ME/target.tmp" ]] || fail "a half-cleaned clone was kept"
  echo "ok a_failed_clean_leaves_no_clone"
}

a_copys_own_worktree_is_never_a_donor() {
  repo_fixture
  local base
  base="$(mktemp -d /tmp/ccm-agent-test-XXXXXX)"
  TMPS+=("$base")
  git -C "$HOME/repo" worktree add -q --detach "$base/wt"
  mkdir -p "$base/wt/target/debug"
  printf '#!/bin/sh\n' >"$base/wt/target/debug/claude-code-manager-app"
  chmod +x "$base/wt/target/debug/claude-code-manager-app"
  [[ "$("$ME/scripts/agent-app.sh" donor 2>/dev/null)" == "$(cd "$HOME/repo/wt-a" && pwd -P)" ]] || fail "took a copy's worktree"
  echo "ok a_copys_own_worktree_is_never_a_donor"
}

list_names_a_running_copy_and_the_holders() {
  fixture
  mkdir -p "$STATE"
  # A copy's app runs as its build's binary: here a copy of sleep under that name.
  mkdir -p "$CO/target/debug"
  cp /bin/sleep "$CO/target/debug/claude-code-manager-app"
  "$CO/target/debug/claude-code-manager-app" 600 &
  SLEEPERS+=($!)
  echo $! >"$STATE/app.pid"
  echo "$CO" >"$STATE/worktree"
  echo "$HOME/sb" >"$STATE/claude-sandbox"
  local out
  out="$("$APP" list)"
  [[ "$out" == *"$CO"$'\n'"  state $STATE, up "*", Claude sessions from $HOME/sb"* ]] || fail "copy: $out"
  [[ "$out" == *"app    $(printf '%7s' "$(cat "$STATE/app.pid")")"* ]] || fail "app row: $out"
  [[ "$out" == *"the bridge did not name it"* ]] || fail "web row: $out"
  [[ "$out" == *"guided sandbox: free"* && "$out" == *"agents' sandbox: free"* ]] || fail "holders: $out"
  echo "ok list_names_a_running_copy_and_the_holders"
}

a_fresh_start_drops_the_last_state_and_keep_state_keeps_it() {
  fixture
  local stores="$HOME/Library/WebKit/claude-code-manager-app/WebsiteDataStore" old=0f0e0d0c-0000-4000-8000-000000000000
  mkdir -p "$STATE/config" "$stores/$old"
  echo "$old" >"$STATE/store"
  : >"$STATE/config/kept"
  [[ "$(exit_of "$APP" start --keep-state)" == 1 ]] || fail "the stub build did not fail"
  [[ -f "$STATE/config/kept" && "$(cat "$STATE/store")" == "$old" && -d "$stores/$old" ]] || fail "--keep-state dropped state"
  [[ "$(exit_of "$APP" start)" == 1 ]] || fail "the stub build did not fail"
  [[ ! -e "$STATE/config/kept" && ! -e "$stores/$old" ]] || fail "a fresh start kept the last run's state"
  [[ "$(cat "$STATE/store")" =~ ^[0-9a-f-]{36}$ && "$(cat "$STATE/store")" != "$old" ]] || fail "no new store: $(cat "$STATE/store")"
  # A store file cut short names nothing: no store is removed for it, and either start names a new one.
  mkdir -p "$stores/$old"
  local flag
  for flag in "" --keep-state; do
    : >"$STATE/store"
    [[ "$(exit_of "$APP" start $flag)" == 1 ]] || fail "the stub build did not fail"
    [[ -d "$stores/$old" ]] || fail "start $flag on an empty store file removed another copy's store"
    [[ "$(cat "$STATE/store")" =~ ^[0-9a-f-]{36}$ ]] || fail "start $flag on an empty store file named none"
  done
  echo "ok a_fresh_start_drops_the_last_state_and_keep_state_keeps_it"
}

# The scrub drops every CLAUDE* variable the caller had, so the copy's cache dir is set after it, on its own state.
the_copy_runs_on_its_own_cache_dir() {
  fixture
  printf '#!/bin/sh\nexit 0\n' >"$HOME/bin/cargo"
  printf '#!/bin/sh\n' >"$HOME/bin/yabai"
  # A vite that serves, so the start gets as far as the app, and an app that records its environment and exits.
  printf '#!/bin/sh\nexec python3 -I -m http.server --bind 127.0.0.1 "$CM_PORT"\n' >"$CO/crates/app/frontend/node_modules/.bin/vite"
  mkdir -p "$CO/target/debug"
  printf '#!/bin/sh\nenv >"%s/app-env"\n' "$HOME" >"$CO/target/debug/claude-code-manager-app"
  chmod +x "$HOME/bin/cargo" "$HOME/bin/yabai" "$CO/target/debug/claude-code-manager-app"
  mkdir -p "$STATE/cache"
  : >"$STATE/cache/discover-cache.db"
  local rc
  rc="$(CLAUDE_CODE_MANAGER_CACHE_DIR="$HOME/Library/Caches/claude-code-manager" exit_of "$APP" start)"
  kill "$(cat "$STATE/vite.pid")" 2>/dev/null || true
  [[ "$rc" == 1 ]] || fail "the stub app did not exit: $rc"
  local got
  got="$(sed -n 's/^CLAUDE_CODE_MANAGER_CACHE_DIR=//p' "$HOME/app-env" 2>/dev/null)"
  [[ "$got" == "$STATE/cache" ]] || fail "the copy's cache dir is '$got', want $STATE/cache"
  [[ ! -e "$STATE/cache/discover-cache.db" ]] || fail "a fresh start kept the last run's cache"
  [[ "$("$APP" paths)" == *$'\n'"cache=$STATE/cache"* ]] || fail "paths: $("$APP" paths)"
  echo "ok the_copy_runs_on_its_own_cache_dir"
}

stop_quits_through_the_bridge_and_signals_only_an_app_that_does_not() {
  fixture
  mkdir -p "$STATE/config"
  # A bridge that ends itself on the quit it is sent, as the app's RunEvent::Exit does.
  python3 -I -c 'import socket, sys
s = socket.socket(socket.AF_UNIX)
s.bind(sys.argv[1])
s.listen(1)
c, _ = s.accept()
open(sys.argv[2], "w").write(c.makefile().readline())
c.sendall(b"{\"ok\": true}\n")' "$STATE/config/agent.sock" "$HOME/quit-request" &
  SLEEPERS+=($!)
  echo $! >"$STATE/app.pid"
  for _ in $(seq 50); do [[ -S "$STATE/config/agent.sock" ]] && break; sleep 0.1; done
  local out
  out="$("$APP" stop 2>&1)"
  [[ "$(cat "$HOME/quit-request" 2>/dev/null)" == '{"cmd":"quit"}' ]] || fail "no quit sent: $out"
  [[ "$out" != *signal* ]] || fail "signalled an app that quit: $out"
  sleeper
  echo "$SLEEPER" >"$STATE/app.pid"
  out="$("$APP" stop 2>&1)"
  [[ "$out" == *"sending it a signal"* ]] || fail "no signal for a copy with no bridge: $out"
  if kill -0 "$SLEEPER" 2>/dev/null; then fail "a copy with no bridge kept running"; fi
  echo "ok stop_quits_through_the_bridge_and_signals_only_an_app_that_does_not"
}

for t in the_donor_is_the_newest_build_not_building_now a_clone_cleans_what_names_another_checkout \
  the_main_checkout_sees_its_worktrees_paths a_failed_clean_leaves_no_clone a_copys_own_worktree_is_never_a_donor \
  list_names_a_running_copy_and_the_holders claude_bin_is_the_stand_in_only flags_that_contradict_or_reach_a_login_are_refused \
  stop_releases_only_an_ended_claimer a_failed_lane_start_gives_the_claim_back a_failed_agy_lane_start_gives_both_claims_back \
  a_failed_restart_keeps_a_running_lane_copys_claim \
  a_running_copy_takes_no_new_flags a_fresh_start_drops_the_last_state_and_keep_state_keeps_it \
  the_copy_runs_on_its_own_cache_dir stop_quits_through_the_bridge_and_signals_only_an_app_that_does_not; do
  (trap 'rc=$?; cleanup; exit $rc' EXIT; "$t")
done
echo "all ok"
