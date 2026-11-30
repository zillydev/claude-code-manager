#!/usr/bin/env bash
# scripts/land.sh against a scratch repo with a bare origin, a stub `proj` and a committed stub scripts/agent-app.sh
# that log their calls, so no real agent copy, todo store or hook is touched.
set -euo pipefail

LAND_SRC="$(cd "$(dirname "$0")/.." && pwd)/land.sh"
TMPS=()

unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY GIT_CEILING_DIRECTORIES PROJ \
  GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

cleanup() {
  local d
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
  cat >"$ROOT/bin/proj" <<EOF
#!/bin/sh
printf '%s|proj %s\n' "\$(pwd -P)" "\$*" >>"$LOG"
case "\$1" in todo) [ -z "\${STUB_TODO_FAILS:-}" ] || exit 1 ;; esac
EOF
  chmod +x "$ROOT/bin/proj"
  export PROJ="$ROOT/bin/proj"
  cp "$LAND_SRC" "$ROOT/land.sh"
  LAND="$ROOT/land.sh"

  git init -q -b main "$REPO"
  git -C "$REPO" config user.name test
  git -C "$REPO" config user.email test@example.com
  git -C "$REPO" config core.hooksPath "$ROOT/hooks"
  echo /worktrees/ >>"$REPO/.git/info/exclude"
  printf 'one\ntwo\n' >"$REPO/a.txt"
  mkdir -p "$REPO/scripts"
  cat >"$REPO/scripts/agent-app.sh" <<EOF
#!/bin/sh
printf '%s|%s %s\n' "\$(pwd -P)" "\$0" "\$*" >>"$LOG"
[ -z "\${STUB_STOP_FAILS:-}" ] || exit 1
EOF
  chmod +x "$REPO/scripts/agent-app.sh"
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
  OUT="$(cd "$dir" && "$BASH" "$LAND" "$@" 2>&1)" || RC=$?
}

state() {
  git -C "$REPO" rev-parse HEAD
  git -C "$REPO" symbolic-ref -q --short HEAD || true
  git -C "$REPO" status --porcelain --untracked-files=all
  git -C "$REPO" for-each-ref --format='%(refname) %(objectname)' refs/heads
  git -C "$REPO" worktree list --porcelain
  if [[ -d "$WT" ]]; then git -C "$WT" status --porcelain --untracked-files=all; fi
}

# A refusal exits with $1, changes nothing and never reaches the worktree's `scripts/agent-app.sh stop` or `proj`.
refuses() {
  local want="$1" dir="$2" before after
  shift 2
  before="$(state)"
  land_in "$dir" "$@"
  after="$(state)"
  [[ "$RC" == "$want" ]] || fail "exit $RC, want $want: $OUT"
  [[ "$before" == "$after" ]] || fail "state changed: $OUT"
  [[ ! -s "$LOG" ]] || fail "agent-app.sh or proj ran: $(cat "$LOG")"
  [[ "$OUT" == *land:* || "$OUT" == usage:* ]] || fail "no reason given: $OUT"
}

squashes_one_commit_and_removes_the_worktree_branch_and_todos() {
  fixture
  local base wt_real
  base="$(git -C "$REPO" rev-parse HEAD)"
  wt_real="$(cd "$WT" && pwd -P)"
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
  [[ "$(cat "$LOG")" == "$wt_real|$wt_real/scripts/agent-app.sh stop"$'\n'"$REPO|proj todo done ab12"$'\n'"$REPO|proj todo done cd34" ]] ||
    fail "calls: $(cat "$LOG")"
  [[ "$OUT" == *"1 commit(s) ahead of origin/main"* ]] || fail "no ahead count: $OUT"
  [[ "$OUT" != *"WIP cap"* ]] || fail "warned with no other worktrees: $OUT"
  [[ "$(git -C "$ROOT/origin.git" rev-parse main)" == "$base" ]] || fail "pushed"
  echo "ok squashes_one_commit_and_removes_the_worktree_branch_and_todos"
}

a_failed_todo_done_warns_and_keeps_the_merge() {
  fixture
  git -C "$REPO" remote remove origin
  STUB_TODO_FAILS=1 land_in "$REPO" "$BR" "Land it" --todo ab12
  [[ "$RC" == 0 ]] || fail "exit $RC: $OUT"
  [[ "$(git -C "$REPO" log -1 --format=%s)" == "Land it" ]] || fail "merge undone: $OUT"
  [[ "$OUT" == *"todo done ab12' failed"* ]] || fail "no warning: $OUT"
  [[ "$OUT" == *"no origin/main"* ]] || fail "no note on the missing origin/main: $OUT"
  echo "ok a_failed_todo_done_warns_and_keeps_the_merge"
}

more_than_two_remaining_worktrees_warn() {
  fixture
  local n
  for n in one two three; do git -C "$REPO" worktree add -q -b "$n" "$REPO/worktrees/$n" main; done
  land_in "$REPO" "$BR" "Land it"
  [[ "$RC" == 0 ]] || fail "exit $RC: $OUT"
  [[ "$OUT" == *"3 active worktrees remain"* ]] || fail "no WIP warning: $OUT"
  : >"$LOG"
  echo x >"$REPO/worktrees/two/x.txt"
  commit "$REPO/worktrees/two" x
  land_in "$REPO" two "Land two"
  [[ "$RC" == 0 ]] || fail "exit $RC: $OUT"
  [[ "$OUT" != *"WIP cap"* ]] || fail "warned at exactly two remaining: $OUT"
  echo "ok more_than_two_remaining_worktrees_warn"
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

a_worktree_without_agent_app_is_refused() {
  fixture
  git -C "$WT" rm -q scripts/agent-app.sh
  git -C "$WT" commit -q -m "drop agent-app"
  refuses 1 "$REPO" "$BR" "Land it"
  [[ "$OUT" == *"no executable scripts/agent-app.sh"* ]] || fail "refused for another reason: $OUT"
  echo "ok a_worktree_without_agent_app_is_refused"
}

a_failed_agent_stop_leaves_main_as_it_was() {
  fixture
  local before wt_real
  wt_real="$(cd "$WT" && pwd -P)"
  before="$(state)"
  STUB_STOP_FAILS=1 land_in "$REPO" "$BR" "Land it" --todo ab12
  [[ "$RC" == 1 ]] || fail "exit $RC: $OUT"
  [[ "$OUT" == *"could not stop the agent copy"*"scripts/agent-app.sh stop"* ]] || fail "no reason given: $OUT"
  [[ "$(state)" == "$before" ]] || fail "state changed: $OUT"
  [[ "$(cat "$LOG")" == "$wt_real|$wt_real/scripts/agent-app.sh stop" ]] || fail "calls: $(cat "$LOG")"
  echo "ok a_failed_agent_stop_leaves_main_as_it_was"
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

for t in squashes_one_commit_and_removes_the_worktree_branch_and_todos a_failed_todo_done_warns_and_keeps_the_merge \
  more_than_two_remaining_worktrees_warn a_dirty_main_checkout_is_refused a_dirty_worktree_is_refused \
  only_the_main_checkout_on_main_may_land a_missing_or_mismatched_worktree_is_refused a_locked_worktree_is_refused \
  a_worktree_without_agent_app_is_refused a_failed_agent_stop_leaves_main_as_it_was a_branch_main_already_has_is_refused a_conflicting_squash_leaves_everything_in_place a_failed_commit_hook_leaves_main_as_it_was bad_arguments_print_usage; do
  (trap 'rc=$?; cleanup; exit $rc' EXIT; "$t")
done
echo "all ok"
