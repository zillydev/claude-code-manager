#!/usr/bin/env bash
# scripts/land.sh against a scratch repo with a bare origin and a stub `ccm` that logs its calls, so no real todo store
# or hook is touched.
set -euo pipefail

LAND_SRC="$(cd "$(dirname "$0")/.." && pwd)/land.sh"
TMPS=()

unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY GIT_CEILING_DIRECTORIES CCM \
  GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

# A lander a test holds in its hook is let go and waited for first, or killed with its whole group, so a failed test
# leaves no process behind.
cleanup() {
  local d
  if [[ -n "${GO:-}" ]]; then
    touch "$GO"
    wait
  fi
  [[ -z "${LANDER:-}" ]] || kill -KILL -- -"$LANDER" 2>/dev/null || true
  for d in "${TMPS[@]+"${TMPS[@]}"}"; do rm -rf "$d"; done
}

fail() { printf 'FAIL %s: %s\n' "${FUNCNAME[1]}" "$*" >&2; exit 1; }

commit() {
  git -C "$1" add -A
  git -C "$1" commit -q -m "$2"
}

# main with one pushed commit, and worktrees/fix/thing two commits ahead on a slashed branch.
fixture() {
  ROOT="$(mktemp -d)"
  TMPS+=("$ROOT")
  ROOT="$(cd "$ROOT" && pwd -P)"
  # core.excludesFile and core.attributesFile fall back to $XDG_CONFIG_HOME/git (or ~/.config/git) even without a global config.
  export HOME="$ROOT" XDG_CONFIG_HOME="$ROOT/xdg"
  REPO="$ROOT/repo"
  LOG="$ROOT/calls.log"
  BR="fix/thing"
  WT="$REPO/worktrees/$BR"
  mkdir -p "$ROOT/bin" "$ROOT/hooks"
  cat >"$ROOT/bin/ccm" <<EOF
#!/bin/sh
printf '%s|ccm %s\n' "\$(pwd -P)" "\$*" >>"$LOG"
case "\$1" in todo) [ -z "\${STUB_TODO_FAILS:-}" ] || exit 1 ;; esac
EOF
  cat >"$ROOT/bin/cargo" <<EOF
#!/bin/sh
printf '%s|cargo %s\n' "\$(pwd -P)" "\$*" >>"$LOG"
[ -z "\${STUB_CARGO_FAILS:-}" ] || exit 1
EOF
  chmod +x "$ROOT/bin/ccm" "$ROOT/bin/cargo"
  export CCM="$ROOT/bin/ccm"
  cp "$LAND_SRC" "$ROOT/land.sh"
  LAND="$ROOT/land.sh"

  git init -q -b main "$REPO"
  git -C "$REPO" config user.name test
  git -C "$REPO" config user.email test@example.com
  git -C "$REPO" config core.hooksPath "$ROOT/hooks"
  echo /worktrees/ >>"$REPO/.git/info/exclude"
  printf 'one\ntwo\n' >"$REPO/a.txt"
  mkdir -p "$REPO/client/scripts"
  cat >"$REPO/client/scripts/install-app.sh" <<EOF
#!/bin/sh
printf '%s|install-app allow=%s skip_teardown=%s\n' "\$(pwd -P)" "\${CCM_ALLOW_AGENT_INSTALL:-}" "\${CCM_SKIP_TEARDOWN:-}" >>"$LOG"
[ -z "\${STUB_INSTALL_FAILS:-}" ] || exit 1
EOF
  chmod +x "$REPO/client/scripts/install-app.sh"
  commit "$REPO" init
  git init -q --bare "$ROOT/origin.git"
  git -C "$REPO" remote add origin "$ROOT/origin.git"
  git -C "$REPO" push -q origin main

  git -C "$REPO" worktree add -q -b "$BR" "$WT" main
  echo new >"$WT/b.txt"
  commit "$WT" "add b"
  echo more >>"$WT/b.txt"
  commit "$WT" "extend b"
}

# Runs land.sh with this test's own bash, so `/bin/bash land_test.sh` holds land.sh to bash 3.2 too.
land_in() {
  local dir="$1"
  shift
  RC=0
  OUT="$(cd "$dir" && PATH="$ROOT/bin:$PATH" "$BASH" "$LAND" "$@" 2>&1)" || RC=$?
}

state() {
  git -C "$REPO" rev-parse HEAD
  git -C "$REPO" symbolic-ref -q --short HEAD || true
  git -C "$REPO" status --porcelain --untracked-files=all
  git -C "$REPO" for-each-ref --format='%(refname) %(objectname)' refs/heads
  git -C "$REPO" worktree list --porcelain
  if [[ -d "$WT" ]]; then git -C "$WT" status --porcelain --untracked-files=all; fi
}

# A refusal exits with $1, changes nothing and never reaches `ccm`.
refuses() {
  local want="$1" dir="$2" before after
  shift 2
  before="$(state)"
  land_in "$dir" "$@"
  after="$(state)"
  [[ "$RC" == "$want" ]] || fail "exit $RC, want $want: $OUT"
  [[ "$before" == "$after" ]] || fail "state changed: $OUT"
  [[ ! -s "$LOG" ]] || fail "ccm ran: $(cat "$LOG")"
  [[ "$OUT" == *land:* || "$OUT" == usage:* ]] || fail "no reason given: $OUT"
}

squashes_one_commit_and_removes_the_worktree_branch_and_todos() {
  fixture
  local base
  base="$(git -C "$REPO" rev-parse HEAD)"
  land_in "$REPO" "$BR" "Land the thing" --todo ab12 --todo cd34
  [[ "$RC" == 0 ]] || fail "exit $RC: $OUT"
  [[ "$(git -C "$REPO" log -1 --format=%s)" == "Land the thing" ]] || fail "no squash commit: $OUT"
  [[ "$(git -C "$REPO" rev-list --count "$base..main")" == 1 ]] || fail "not a single commit"
  [[ "$(git -C "$REPO" rev-parse HEAD^)" == "$base" ]] || fail "not on top of main"
  [[ "$(git -C "$REPO" rev-list --count HEAD^@)" == 1 ]] || fail "a merge commit, not a squash"
  [[ "$(cat "$REPO/b.txt")" == $'new\nmore' ]] || fail "the branch's files are missing"
  [[ -z "$(git -C "$REPO" status --porcelain --untracked-files=all)" ]] || fail "main left dirty"
  [[ ! -e "$WT" ]] || fail "worktree left behind"
  [[ ! -e "$REPO/worktrees/fix" ]] || fail "empty parent dir left behind"
  [[ -d "$REPO/worktrees" ]] || fail "removed worktrees/ itself"
  if git -C "$REPO" show-ref -q --verify "refs/heads/$BR"; then fail "branch not deleted"; fi
  [[ "$(git -C "$REPO" worktree list --porcelain | grep -c '^worktree ')" == 1 ]] || fail "worktree still registered"
  [[ "$(cat "$LOG")" == "$REPO|ccm todo done ab12"$'\n'"$REPO|ccm todo done cd34" ]] ||
    fail "calls: $(cat "$LOG")"
  [[ "$OUT" == *"pushed main to origin/main"* ]] || fail "no push confirmation: $OUT"
  [[ "$OUT" != *"WIP cap"* ]] || fail "warned with no other worktrees: $OUT"
  [[ "$(git -C "$ROOT/origin.git" rev-parse main)" == "$(git -C "$REPO" rev-parse HEAD)" ]] || fail "not pushed to origin/main"
  echo "ok squashes_one_commit_and_removes_the_worktree_branch_and_todos"
}

a_failed_todo_done_warns_and_keeps_the_merge() {
  fixture
  git -C "$REPO" remote remove origin
  STUB_TODO_FAILS=1 land_in "$REPO" "$BR" "Land it" --todo ab12
  [[ "$RC" == 0 ]] || fail "exit $RC: $OUT"
  [[ "$(git -C "$REPO" log -1 --format=%s)" == "Land it" ]] || fail "merge undone: $OUT"
  [[ "$OUT" == *"todo done ab12' failed"* ]] || fail "no warning: $OUT"
  [[ "$OUT" == *"no origin remote; skipped push"* ]] || fail "no note on missing origin: $OUT"
  echo "ok a_failed_todo_done_warns_and_keeps_the_merge"
}

many_remaining_worktrees_land_without_warning() {
  fixture
  local n
  for n in one two three; do git -C "$REPO" worktree add -q -b "$n" "$REPO/worktrees/$n" main; done
  land_in "$REPO" "$BR" "Land it"
  [[ "$RC" == 0 ]] || fail "exit $RC: $OUT"
  [[ "$OUT" != *"WIP cap"* ]] || fail "unexpected WIP cap warning: $OUT"
  echo "ok many_remaining_worktrees_land_without_warning"
}

a_dirty_main_checkout_is_refused() {
  fixture
  echo changed >>"$REPO/a.txt"
  refuses 1 "$REPO" "$BR" "Land it"
  git -C "$REPO" checkout -q -- a.txt
  echo stray >"$REPO/stray.txt"
  refuses 1 "$REPO" "$BR" "Land it"
  echo "ok a_dirty_main_checkout_is_refused"
}

a_dirty_worktree_is_refused() {
  fixture
  echo changed >>"$WT/b.txt"
  refuses 1 "$REPO" "$BR" "Land it"
  git -C "$WT" checkout -q -- b.txt
  echo stray >"$WT/stray.txt"
  refuses 1 "$REPO" "$BR" "Land it"
  echo "ok a_dirty_worktree_is_refused"
}

only_the_main_checkout_on_main_may_land() {
  fixture
  refuses 1 "$WT" "$BR" "Land it"
  [[ "$OUT" == *"not the linked worktree"* ]] || fail "refused for another reason: $OUT"
  git -C "$REPO" checkout -q -b other
  refuses 1 "$REPO" "$BR" "Land it"
  git -C "$REPO" checkout -q --detach main
  refuses 1 "$REPO" "$BR" "Land it"
  echo "ok only_the_main_checkout_on_main_may_land"
}

a_missing_or_mismatched_worktree_is_refused() {
  fixture
  refuses 1 "$REPO" fix/other "Land it"
  git -C "$REPO" branch -q fix/other "$BR"
  mkdir -p "$REPO/worktrees/fix/other"
  refuses 1 "$REPO" fix/other "Land it"
  rmdir "$REPO/worktrees/fix/other"
  git -C "$REPO" worktree add -q "$REPO/worktrees/fix/other" fix/other
  git -C "$REPO/worktrees/fix/other" checkout -q -b elsewhere
  refuses 1 "$REPO" fix/other "Land it"
  git -C "$REPO" worktree remove "$REPO/worktrees/fix/other"
  # A same-named branch checked out from another repo's worktree.
  git init -q -b main "$ROOT/stranger"
  git -C "$ROOT/stranger" commit -q --allow-empty -m init
  git -C "$ROOT/stranger" worktree add -q -b fix/other "$REPO/worktrees/fix/other" main
  refuses 1 "$REPO" fix/other "Land it"
  [[ "$OUT" == *"belongs to another repository"* ]] || fail "refused for another reason: $OUT"
  echo "ok a_missing_or_mismatched_worktree_is_refused"
}

a_locked_worktree_is_refused() {
  fixture
  git -C "$REPO" worktree lock "$WT"
  refuses 1 "$REPO" "$BR" "Land it"
  [[ "$OUT" == *"is locked"* ]] || fail "refused for another reason: $OUT"
  echo "ok a_locked_worktree_is_refused"
}

a_branch_main_already_has_is_refused() {
  fixture
  git -C "$REPO" worktree add -q -b fix/empty "$REPO/worktrees/fix/empty" main
  refuses 1 "$REPO" fix/empty "Land it"
  refuses 1 "$REPO" main "Land it"
  echo "ok a_branch_main_already_has_is_refused"
}

a_conflicting_squash_leaves_everything_in_place() {
  fixture
  printf 'one\nmain side\n' >"$REPO/a.txt"
  commit "$REPO" "main edits a"
  printf 'one\nbranch side\n' >"$WT/a.txt"
  commit "$WT" "branch edits a"
  refuses 1 "$REPO" "$BR" "Land it"
  [[ "$OUT" == *"main has moved"* ]] || fail "refused for another reason: $OUT"
  [[ -d "$WT" ]] || fail "worktree removed"
  git -C "$REPO" show-ref -q --verify "refs/heads/$BR" || fail "branch deleted"
  [[ ! -e "$REPO/.git/SQUASH_MSG" ]] || fail "squash message left behind"
  echo "ok a_conflicting_squash_leaves_everything_in_place"
}

a_failed_commit_hook_leaves_main_as_it_was() {
  fixture
  local before
  printf '#!/bin/sh\necho hook says no >&2\nexit 1\n' >"$ROOT/hooks/pre-commit"
  chmod +x "$ROOT/hooks/pre-commit"
  before="$(state)"
  land_in "$REPO" "$BR" "Land it"
  [[ "$RC" == 1 ]] || fail "exit $RC: $OUT"
  [[ "$OUT" == *"hook says no"* ]] || fail "hook output hidden: $OUT"
  [[ "$(state)" == "$before" ]] || fail "state changed: $OUT"
  [[ ! -e "$REPO/.git/SQUASH_MSG" ]] || fail "squash message left behind"
  # A formatting hook that rewrites a staged file before failing must not block the rollback.
  printf '#!/bin/sh\necho tampered >>b.txt\nexit 1\n' >"$ROOT/hooks/pre-commit"
  land_in "$REPO" "$BR" "Land it"
  [[ "$RC" == 1 ]] || fail "exit $RC with a rewriting hook: $OUT"
  [[ "$OUT" == *"main is unchanged"* ]] || fail "no reason given: $OUT"
  [[ "$(state)" == "$before" ]] || fail "state changed by a rewriting hook: $OUT"
  [[ ! -e "$REPO/.git/SQUASH_MSG" ]] || fail "squash message left behind by a rewriting hook"
  echo "ok a_failed_commit_hook_leaves_main_as_it_was"
}

no_lock() { [[ ! -e "$REPO/.git/land.lock" ]] || fail "the land lock outlived its lander: $(cat "$REPO/.git/land.lock/holder" 2>/dev/null)"; }

a_branch_main_moved_past_is_refused_until_rebased() {
  fixture
  echo other >"$REPO/c.txt"
  commit "$REPO" "main moves on"
  # The squash would merge cleanly, but nothing verified main's c.txt beside the branch's b.txt.
  git -C "$REPO" merge-tree --write-tree main "refs/heads/$BR" >/dev/null || fail "the fixture's squash conflicts"
  refuses 1 "$REPO" "$BR" "Land it"
  [[ "$OUT" == *"main has moved since $BR was rebased"* ]] || fail "refused for another reason: $OUT"
  no_lock
  git -C "$WT" rebase -q main
  land_in "$REPO" "$BR" "Land it"
  [[ "$RC" == 0 ]] || fail "exit $RC once rebased: $OUT"
  [[ "$(cat "$REPO/c.txt")" == other && "$(cat "$REPO/b.txt")" == $'new\nmore' ]] || fail "main lost a side"
  no_lock
  echo "ok a_branch_main_moved_past_is_refused_until_rebased"
}

two_landers_never_both_merge() {
  fixture
  local other="$REPO/worktrees/fix/other" base holder
  base="$(git -C "$REPO" rev-parse HEAD)"
  git -C "$REPO" worktree add -q -b fix/other "$other" main
  echo other >"$other/c.txt"
  commit "$other" "add c"
  # The first lander waits in its commit hook, holding main, until the test lets it go.
  printf '#!/bin/sh\ntouch "%s/in-hook"\nuntil [ -e "%s/go" ]; do sleep 0.05; done\n' "$ROOT" "$ROOT" >"$ROOT/hooks/pre-commit"
  chmod +x "$ROOT/hooks/pre-commit"
  GO="$ROOT/go"
  (cd "$REPO" && "$BASH" "$LAND" "$BR" "Land first" >"$ROOT/first.out" 2>&1; echo $? >"$ROOT/first.rc") &
  local first=$! i
  for i in $(seq 200); do [[ -e "$ROOT/in-hook" ]] && break; sleep 0.05; done
  [[ -e "$ROOT/in-hook" ]] || fail "the first lander never reached its commit: $(cat "$ROOT/first.out")"
  holder="$(cat "$REPO/.git/land.lock/holder")"
  [[ "$holder" == *" $BR" ]] || fail "the lock names $holder, not the first lander's $BR"
  refuses 1 "$REPO" fix/other "Land second"
  [[ "$OUT" == *"another land.sh holds main ($holder,"* ]] || fail "refused for another reason: $OUT"
  touch "$GO"
  wait "$first"
  [[ "$(cat "$ROOT/first.rc")" == 0 ]] || fail "the first lander failed: $(cat "$ROOT/first.out")"
  no_lock
  # Its main is not the one fix/other was verified on.
  refuses 1 "$REPO" fix/other "Land second"
  [[ "$OUT" == *"main has moved"* ]] || fail "refused for another reason: $OUT"
  git -C "$other" rebase -q main
  land_in "$REPO" fix/other "Land second"
  [[ "$RC" == 0 ]] || fail "exit $RC once rebased: $OUT"
  [[ "$(git -C "$REPO" log --format=%s "$base..main" | tr '\n' '|')" == "Land second|Land first|" ]] ||
    fail "main is not one squash per lander: $(git -C "$REPO" log --oneline "$base..main")"
  no_lock
  echo "ok two_landers_never_both_merge"
}

# ^C mid-hook reaches land.sh, git and the hook alike (one process group, as a terminal's foreground job), and leaves
# main, the branch and its worktree as they were, with no squash staged and no lock.
an_interrupt_during_the_commit_hook_leaves_main_as_it_was() {
  fixture
  local before rc=0 i
  # The hook forks nothing and becomes the sleep: a shell whose child ends just as ^C lands takes the ^C as handled and
  # runs on.
  printf '#!/bin/sh\n: >"%s/in-hook"\nexec sleep 30\n' "$ROOT" >"$ROOT/hooks/pre-commit"
  chmod +x "$ROOT/hooks/pre-commit"
  before="$(state)"
  # Its own process group, with INT reset by perl: a background job can start with INT ignored, and no shell can trap or
  # reset a signal ignored on entry.
  (cd "$REPO" && exec perl -e '$SIG{INT} = "DEFAULT"; setpgrp(0, 0) or die "setpgrp: $!"; exec @ARGV' "$BASH" "$LAND" "$BR" "Land it" \
    >"$ROOT/land.out" 2>&1) &
  LANDER=$!
  for i in $(seq 200); do [[ -e "$ROOT/in-hook" ]] && break; sleep 0.05; done
  [[ -e "$ROOT/in-hook" ]] || fail "the lander never reached its commit hook: $(cat "$ROOT/land.out")"
  [[ -n "$(git -C "$REPO" diff --cached --name-only)" ]] || fail "no squash staged while the hook runs"
  kill -INT -- -"$LANDER"
  wait "$LANDER" || rc=$?
  LANDER=""
  [[ "$rc" == 130 ]] || fail "exit $rc, not 130, so land.sh's INT trap did not run: $(cat "$ROOT/land.out")"
  [[ "$(state)" == "$before" ]] || fail "an interrupted land changed main: $(git -C "$REPO" status --short) $(cat "$ROOT/land.out")"
  [[ ! -e "$REPO/.git/SQUASH_MSG" ]] || fail "squash message left behind"
  no_lock
  [[ ! -s "$LOG" ]] || fail "ccm ran: $(cat "$LOG")"
  echo "ok an_interrupt_during_the_commit_hook_leaves_main_as_it_was"
}

a_lock_a_gone_lander_left_is_reported_not_taken() {
  fixture
  local dead
  sh -c 'exit 0' &
  dead=$!
  wait "$dead"
  mkdir "$REPO/.git/land.lock"
  echo "$dead fix/old" >"$REPO/.git/land.lock/holder"
  refuses 1 "$REPO" "$BR" "Land it"
  [[ "$OUT" == *"a land that is gone ($dead fix/old) left $REPO/.git/land.lock"* ]] || fail "refused for another reason: $OUT"
  [[ -d "$REPO/.git/land.lock" ]] || fail "a refused lander removed another's lock"
  rm -rf "$REPO/.git/land.lock"
  land_in "$REPO" "$BR" "Land it"
  [[ "$RC" == 0 ]] || fail "exit $RC once the lock is gone: $OUT"
  echo "ok a_lock_a_gone_lander_left_is_reported_not_taken"
}

bad_arguments_print_usage() {
  fixture
  refuses 2 "$REPO"
  refuses 2 "$REPO" "$BR"
  refuses 2 "$REPO" "$BR" "  "
  refuses 2 "$REPO" "$BR" "Land it" --todo
  refuses 2 "$REPO" "$BR" "Land it" --todo --todo
  refuses 2 "$REPO" "$BR" "Land it" --push
  refuses 2 "$REPO" --todo "Land it"
  refuses 1 "$REPO" "fix..bad" "Land it"
  echo "ok bad_arguments_print_usage"
}

land_touching() {
  local f
  fixture
  for f in "$@"; do
    mkdir -p "$(dirname "$WT/$f")"
    echo changed >"$WT/$f"
  done
  commit "$WT" "touch $*"
  land_in "$REPO" "$BR" "Land it"
  [[ "$RC" == 0 ]] || fail "exit $RC: $OUT"
}

a_land_touching_ccm_rebuilds_ccm() {
  land_touching crates/cli/src/main.rs skills/session-run/SKILL.md
  [[ "$OUT" == *"rebuilding ccm (changed: crates/cli skills/session-run)"* ]] || fail "no rebuild notice: $OUT"
  [[ "$(cat "$LOG")" == "$REPO|cargo install --path $REPO/crates/cli --locked" ]] || fail "unexpected calls: $(cat "$LOG")"
  echo "ok a_land_touching_ccm_rebuilds_ccm"
}

every_ccm_source_rebuilds_ccm() {
  local sub_dir p idx=0 i failed=0
  local pids=()
  sub_dir="$(mktemp -d)"
  TMPS+=("$sub_dir")
  for p in crates/orch/src/lib.rs crates/core/x.rs crates/query/x.rs client/crates/ccm-core/x.rs client/crates/ccm-domain/x.rs \
    Cargo.toml Cargo.lock client/Cargo.toml skills/session-read/SKILL.md; do
    (
      TMPS=()
      trap 'rc=$?; cleanup; exit $rc' EXIT
      land_touching "$p"
      grep -Fq "$REPO|cargo install --path $REPO/crates/cli --locked" "$LOG" || fail "did not rebuild ccm for $p: $(cat "$LOG")"
    ) >"$sub_dir/$idx.log" 2>&1 </dev/null &
    pids+=("$!")
    idx=$((idx + 1))
  done
  for i in "${!pids[@]}"; do
    if ! wait "${pids[$i]}"; then
      cat "$sub_dir/$i.log" >&2
      failed=$((failed + 1))
    fi
  done
  [[ "$failed" -eq 0 ]] || fail "$failed CCM_SOURCES case(s) failed (above)"
  echo "ok every_ccm_source_rebuilds_ccm"
}

a_land_touching_app_installs_app_with_agent_override() {
  land_touching client/crates/ccm-ui/src/lib.rs
  [[ "$(cat "$LOG")" == "$REPO|install-app allow=1 skip_teardown=1" ]] || fail "unexpected calls for client-only change: $(cat "$LOG")"
  cleanup
  TMPS=()
  land_touching crates/core/src/lib.rs
  [[ "$(cat "$LOG")" == "$REPO|install-app allow=1 skip_teardown=1"$'\n'"$REPO|cargo install --path $REPO/crates/cli --locked" ]] ||
    fail "expected app install then ccm rebuild for shared crate: $(cat "$LOG")"
  echo "ok a_land_touching_app_installs_app_with_agent_override"
}

a_land_touching_unrelated_files_skips_installs() {
  land_touching README.md crates/cli-extra/x.rs skills/other/SKILL.md
  [[ ! -s "$LOG" ]] || fail "unexpected install calls for unrelated paths: $(cat "$LOG")"
  echo "ok a_land_touching_unrelated_files_skips_installs"
}

no_ship_defers_and_final_land_ships_whole_batch() {
  fixture
  local base other="$REPO/worktrees/fix/ui"
  base="$(git -C "$REPO" rev-parse HEAD)"
  mkdir -p "$WT/crates/cli/src"
  echo changed >"$WT/crates/cli/src/main.rs"
  commit "$WT" "touch cli"
  land_in "$REPO" "$BR" "Land cli" --no-ship
  [[ "$RC" == 0 ]] || fail "first --no-ship land failed: $OUT"
  [[ "$(git -C "$ROOT/origin.git" rev-parse main)" == "$base" ]] || fail "--no-ship pushed early"
  [[ ! -s "$LOG" ]] || fail "--no-ship ran installs early: $(cat "$LOG")"
  [[ "$OUT" == *"deferred with --no-ship"* ]] || fail "no deferral note: $OUT"

  git -C "$REPO" worktree add -q -b fix/ui "$other" main
  mkdir -p "$other/client/crates/ccm-ui/src"
  echo changed >"$other/client/crates/ccm-ui/src/lib.rs"
  commit "$other" "touch ui"
  land_in "$REPO" fix/ui "Land ui"
  [[ "$RC" == 0 ]] || fail "final ship land failed: $OUT"
  [[ "$(git -C "$ROOT/origin.git" rev-parse main)" == "$(git -C "$REPO" rev-parse HEAD)" ]] || fail "final land did not push batch"
  [[ "$(cat "$LOG")" == "$REPO|install-app allow=1 skip_teardown=1"$'\n'"$REPO|cargo install --path $REPO/crates/cli --locked" ]] ||
    fail "final land did not install app then rebuild ccm for batch: $(cat "$LOG")"
  echo "ok no_ship_defers_and_final_land_ships_whole_batch"
}

a_failed_push_keeps_landed_commit_and_skips_installs() {
  fixture
  mkdir -p "$WT/client/crates/ccm-ui/src"
  echo changed >"$WT/client/crates/ccm-ui/src/lib.rs"
  commit "$WT" "touch ui"
  printf '#!/bin/sh\necho push rejected >&2\nexit 1\n' >"$ROOT/origin.git/hooks/pre-receive"
  chmod +x "$ROOT/origin.git/hooks/pre-receive"
  land_in "$REPO" "$BR" "Land ui"
  [[ "$RC" == 1 ]] || fail "failed push exited $RC: $OUT"
  [[ "$(git -C "$REPO" log -1 --format=%s)" == "Land ui" ]] || fail "failed push rolled back landed commit"
  [[ ! -s "$LOG" ]] || fail "failed push still ran installs: $(cat "$LOG")"
  no_lock
  echo "ok a_failed_push_keeps_landed_commit_and_skips_installs"
}

# The fixture's repo moved to <space>/repos/<id> with $BR open in a workspace, and a `ccm` that lands as the real one does.
space_fixture() {
  fixture
  git -C "$REPO" worktree remove "$WT"
  mkdir -p "$ROOT/space/repos" "$ROOT/space/w/one"
  mv "$REPO" "$ROOT/space/repos/019b3f2a-7c41-7000-8000-000000000001"
  REPO="$ROOT/space/repos/019b3f2a-7c41-7000-8000-000000000001"
  WT="$ROOT/space/w/one/worktrees/app"
  git -C "$REPO" worktree add -q "$WT" "$BR"
  # The app installer in the repo logs through its own path, which the move does not change.
  cat >"$ROOT/bin/ccm" <<EOF
#!/bin/sh
set -e
printf '%s|ccm %s\n' "\$(pwd -P)" "\$*" >>"$LOG"
[ "\$1 \$2" = "repo land" ] || exit 0
[ -z "\${STUB_LAND_FAILS:-}" ] || { echo "ccm says no" >&2; exit 1; }
branch=\$(git -C "worktrees/\$3" symbolic-ref --short HEAD)
if [ ! -e "\$(pwd -P).land.json" ]; then
  git -C "$REPO" merge --squash -q "\$branch" >/dev/null
  git -C "$REPO" commit -q -m "\$5"
  git -C "$REPO" push -q origin main
  printf '{\n  "dir": "%s",\n  "branch": "%s"\n}' "\$3" "\$branch" >"\$(pwd -P).land.json"
fi
[ -z "\${STUB_LAND_STOPS:-}" ] || { echo "ccm stopped" >&2; exit 1; }
rm "\$(pwd -P).land.json"
git -C "$REPO" worktree remove "\$(pwd -P)/worktrees/\$3"
git -C "$REPO" branch -q -D "\$branch"
EOF
  chmod +x "$ROOT/bin/ccm"
}

a_space_lands_through_ccm_and_installs_the_whole_batch() {
  space_fixture
  local base work="$ROOT/space/w/one"
  base="$(git -C "$REPO" rev-parse HEAD)"
  mkdir -p "$WT/crates/cli/src"
  echo changed >"$WT/crates/cli/src/main.rs"
  commit "$WT" "touch cli"
  land_in "$REPO" "$BR" "Land cli" --todo ab12 --no-ship
  [[ "$RC" == 0 ]] || fail "exit $RC: $OUT"
  [[ "$(cat "$LOG")" == "$work|ccm repo land app -m Land cli"$'\n'"$work|ccm todo done ab12" ]] || fail "calls: $(cat "$LOG")"
  [[ "$OUT" == *"installs deferred with --no-ship"* ]] || fail "no deferral note: $OUT"
  [[ "$(git -C "$REPO" rev-parse refs/land/ship-base)" == "$base" ]] || fail "lost where the batch began"

  : >"$LOG"
  git -C "$REPO" worktree add -q -b fix/ui "$WT" main
  mkdir -p "$WT/client/crates/ccm-ui/src"
  echo changed >"$WT/client/crates/ccm-ui/src/lib.rs"
  commit "$WT" "touch ui"
  STUB_INSTALL_FAILS=1 land_in "$REPO" fix/ui "Land ui"
  [[ "$RC" == 1 ]] || fail "a failed install exited $RC: $OUT"
  git -C "$REPO" rev-parse -q --verify refs/land/ship-base >/dev/null || fail "a failed install is forgotten"

  : >"$LOG"
  git -C "$REPO" worktree add -q -b fix/doc "$WT" main
  echo doc >"$WT/doc.txt"
  commit "$WT" "touch docs"
  land_in "$REPO" fix/doc "Land doc"
  [[ "$RC" == 0 ]] || fail "exit $RC: $OUT"
  [[ "$(cat "$LOG")" == "$work|ccm repo land app -m Land doc"$'\n'"$REPO|install-app allow=1 skip_teardown=1"$'\n'"$REPO|cargo install --path $REPO/crates/cli --locked" ]] ||
    fail "the batch's installs did not run: $(cat "$LOG")"
  [[ "$(git -C "$REPO" rev-parse refs/land/ship-base)" == "$(git -C "$REPO" rev-parse HEAD)" ]] || fail "the installs are not recorded"

  # One landed by ccm alone since then, and one that stopped after origin took it.
  : >"$LOG"
  mkdir -p "$REPO/crates/cli/src"
  echo again >"$REPO/crates/cli/src/main.rs"
  commit "$REPO" "landed by ccm alone"
  git -C "$REPO" push -q origin main
  git -C "$REPO" worktree add -q -b fix/last "$WT" main
  echo more >>"$WT/doc.txt"
  commit "$WT" "touch docs again"
  STUB_LAND_STOPS=1 land_in "$REPO" fix/last "Land last" --todo cd34
  [[ "$RC" == 1 && "$OUT" == *"run this again"* ]] || fail "exit $RC: $OUT"
  : >"$LOG"
  land_in "$REPO" fix/last "Land last" --todo cd34
  [[ "$RC" == 0 ]] || fail "exit $RC on the retry: $OUT"
  [[ "$(cat "$LOG")" == "$work|ccm repo land app -m Land last"$'\n'"$work|ccm todo done cd34"$'\n'"$REPO|cargo install --path $REPO/crates/cli --locked" ]] ||
    fail "the retry did not finish the landing: $(cat "$LOG")"
  [[ "$(git -C "$REPO" log --format=%s | grep -c '^Land last$')" == 1 ]] || fail "landed twice"
  no_lock
  echo "ok a_space_lands_through_ccm_and_installs_the_whole_batch"
}

a_space_refuses_what_ccm_or_origin_would() {
  space_fixture
  refuses 1 "$REPO" fix/other "Land it"
  [[ "$OUT" == *"no workspace"* ]] || fail "refused for another reason: $OUT"
  echo stray >"$WT/stray.txt"
  refuses 1 "$REPO" "$BR" "Land it"
  rm "$WT/stray.txt"
  STUB_LAND_FAILS=1 land_in "$REPO" "$BR" "Land it"
  [[ "$RC" == 1 && "$OUT" == *"ccm says no"* && "$OUT" == *"ccm repo land app"* ]] || fail "exit $RC: $OUT"
  : >"$LOG"
  # Another Mac pushed since the gates ran, which only origin knows.
  git clone -q -b main "$ROOT/origin.git" "$ROOT/elsewhere"
  git -C "$ROOT/elsewhere" -c user.name=test -c user.email=test@example.com commit -q --allow-empty -m "elsewhere"
  git -C "$ROOT/elsewhere" push -q origin main
  refuses 1 "$REPO" "$BR" "Land it"
  [[ "$OUT" == *"main has moved on origin"* ]] || fail "refused for another reason: $OUT"
  no_lock
  echo "ok a_space_refuses_what_ccm_or_origin_would"
}

# Every crate `ccm` compiles from this repo lies under land.sh's CCM_SOURCES, so a new path dep cannot skip the rebuild.
ccm_sources_cover_the_cli_path_dependencies() {
  local repo tree dirs dir s covered missing=""
  repo="$(cd "$(dirname "$LAND_SRC")/.." && pwd -P)"
  eval "$(sed -n '/^CCM_SOURCES=(/,/)$/p' "$LAND_SRC")"
  tree="$(cd "$repo" && cargo tree -p claude-code-manager-cli -e normal,build --target all --prefix none --format '{p}' --locked)" ||
    fail "cargo tree failed for claude-code-manager-cli"
  dirs="$(printf '%s\n' "$tree" | sed -n -e 's/ (\*)$//' -e 's/^.* (\(\/[^)]*\))$/\1/p' | sort -u)"
  [[ "$dirs" == *"$repo/crates/cli"* ]] || fail "parsed no local crate paths from cargo tree: $tree"
  while read -r dir; do
    dir="${dir#"$repo"/}"
    covered=""
    for s in "${CCM_SOURCES[@]}"; do [[ "$dir" == "$s" || "$dir" == "$s"/* ]] && covered=1; done
    [[ -n "$covered" ]] || missing+=" $dir"
  done <<<"$dirs"
  [[ -z "$missing" ]] || fail "ccm builds from${missing}; add them to CCM_SOURCES in scripts/land.sh"
  echo "ok ccm_sources_cover_the_cli_path_dependencies"
}

RUN_DIR="$(mktemp -d)"
trap 'rm -rf "$RUN_DIR"' EXIT
tests=(
  squashes_one_commit_and_removes_the_worktree_branch_and_todos
  a_failed_todo_done_warns_and_keeps_the_merge
  many_remaining_worktrees_land_without_warning
  a_dirty_main_checkout_is_refused
  a_dirty_worktree_is_refused
  only_the_main_checkout_on_main_may_land
  a_missing_or_mismatched_worktree_is_refused
  a_locked_worktree_is_refused
  a_branch_main_already_has_is_refused
  a_conflicting_squash_leaves_everything_in_place
  a_failed_commit_hook_leaves_main_as_it_was
  a_branch_main_moved_past_is_refused_until_rebased
  two_landers_never_both_merge
  a_lock_a_gone_lander_left_is_reported_not_taken
  an_interrupt_during_the_commit_hook_leaves_main_as_it_was
  a_land_touching_ccm_rebuilds_ccm
  every_ccm_source_rebuilds_ccm
  a_land_touching_app_installs_app_with_agent_override
  a_land_touching_unrelated_files_skips_installs
  no_ship_defers_and_final_land_ships_whole_batch
  a_failed_push_keeps_landed_commit_and_skips_installs
  a_space_lands_through_ccm_and_installs_the_whole_batch
  a_space_refuses_what_ccm_or_origin_would
  ccm_sources_cover_the_cli_path_dependencies
  bad_arguments_print_usage
)
pids=()
for t in "${tests[@]}"; do
  (trap 'rc=$?; cleanup; exit $rc' EXIT; "$t") >"$RUN_DIR/$t.log" 2>&1 </dev/null &
  pids+=("$!")
done
failed=0
for i in "${!pids[@]}"; do
  if ! wait "${pids[$i]}"; then
    failed=$((failed + 1))
  fi
  cat "$RUN_DIR/${tests[$i]}.log"
done
[[ "$failed" -eq 0 ]] || { printf 'FAIL: %d of %d test(s) failed\n' "$failed" "${#pids[@]}" >&2; exit 1; }
echo "all ok"
