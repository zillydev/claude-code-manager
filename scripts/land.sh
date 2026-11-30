#!/usr/bin/env bash
# Land worktrees/<branch> on main as one squash commit, then remove the worktree and branch and close its todos.
# Run from the main checkout only after the user said "merge". Never pushes.
set -euo pipefail

PROJ="${PROJ:-proj}"

usage() {
  echo 'usage: scripts/land.sh <branch> "<commit message>" [--todo <id> ...]' >&2
  exit 2
}
die() { printf 'land: %s\n' "$*" >&2; exit 1; }
warn() { printf 'land: warning: %s\n' "$*" >&2; }
real() { (cd "$1" && pwd -P); }

[[ $# -ge 2 ]] || usage
BRANCH="$1"
MSG="$2"
shift 2
[[ -n "$BRANCH" && "$BRANCH" != -* ]] || usage
[[ -n "${MSG//[[:space:]]/}" ]] || usage
TODOS=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --todo)
      [[ $# -ge 2 && -n "$2" && "$2" != -* ]] || usage
      TODOS+=("$2")
      shift 2
      ;;
    *) usage ;;
  esac
done
[[ "$BRANCH" != main ]] || die "refusing to land main onto itself"
git check-ref-format --branch "$BRANCH" >/dev/null 2>&1 || die "not a valid branch name: $BRANCH"

# Every check runs before anything changes, so a refusal leaves main, the worktree and the branch as they were.
TOP="$(git rev-parse --show-toplevel 2>/dev/null)" || die "not inside a git repository"
TOP="$(real "$TOP")"
cd "$TOP"
[[ "$(real "$(git rev-parse --path-format=absolute --git-dir)")" == "$(real "$(git rev-parse --path-format=absolute --git-common-dir)")" ]] ||
  die "run from the main checkout, not the linked worktree $TOP"
[[ "$(git symbolic-ref --short -q HEAD || true)" == main ]] || die "the main checkout is not on main"
[[ -z "$(git status --porcelain --untracked-files=all)" ]] || die "the main checkout has uncommitted or untracked changes"

WT="$TOP/worktrees/$BRANCH"
[[ -d "$WT" ]] || die "no worktree at worktrees/$BRANCH"
WT="$(real "$WT")"
[[ "$(git -C "$WT" rev-parse --show-toplevel 2>/dev/null || true)" == "$WT" ]] ||
  die "worktrees/$BRANCH is not a git worktree"
[[ "$(real "$(git -C "$WT" rev-parse --path-format=absolute --git-common-dir)")" == "$(real "$(git rev-parse --path-format=absolute --git-common-dir)")" ]] ||
  die "worktrees/$BRANCH belongs to another repository"
[[ "$(git -C "$WT" symbolic-ref --short -q HEAD || true)" == "$BRANCH" ]] ||
  die "worktrees/$BRANCH is not on branch $BRANCH"
[[ -z "$(git -C "$WT" status --porcelain --untracked-files=all)" ]] ||
  die "worktrees/$BRANCH has uncommitted or untracked changes"
# `git worktree lock` marks its admin dir with a `locked` file, and `git worktree remove` then refuses it.
[[ ! -e "$(git -C "$WT" rev-parse --path-format=absolute --git-dir)/locked" ]] ||
  die "worktrees/$BRANCH is locked; unlock it with 'git worktree unlock worktrees/$BRANCH' first"
[[ "$(git rev-list --count "main..refs/heads/$BRANCH")" -gt 0 ]] || die "$BRANCH has no commits that main lacks"
AGENT_APP="$WT/scripts/agent-app.sh"
[[ -x "$AGENT_APP" ]] || die "worktrees/$BRANCH has no executable scripts/agent-app.sh to stop its agent copy with"

# merge-tree computes the squash result without touching the index, so conflicts and no-op merges stop here.
if ! MERGED="$(git merge-tree --write-tree --no-messages main "refs/heads/$BRANCH")"; then
  die "$BRANCH does not merge cleanly into main; rebase it on main in its worktree first"
fi
MERGED="${MERGED%%$'\n'*}"
[[ "$MERGED" != "$(git rev-parse 'main^{tree}')" ]] || die "squashing $BRANCH into main changes nothing"

(cd "$WT" && "$AGENT_APP" stop) || die "could not stop the agent copy of worktrees/$BRANCH (scripts/agent-app.sh stop)"

# main was clean before the squash, so a hard reset only drops the squash (and anything a failing hook staged).
undo_squash() {
  git reset -q --hard HEAD
  rm -f "$(git rev-parse --path-format=absolute --git-dir)/SQUASH_MSG"
}
if ! git merge --squash -q "refs/heads/$BRANCH" >/dev/null; then
  undo_squash
  die "squash-merging $BRANCH failed; main is unchanged"
fi
if git diff --cached --quiet; then
  undo_squash
  die "squashing $BRANCH into main changes nothing"
fi
if ! git commit -q -m "$MSG"; then
  undo_squash
  die "the commit failed (see the hook output above); main is unchanged"
fi
echo "landed $BRANCH on main as $(git log -1 --format='%h %s')"

git worktree remove "$WT" || die "committed, but could not remove worktrees/$BRANCH; remove it and delete $BRANCH by hand"
# A slashed branch leaves its parent dirs (worktrees/fix for fix/x); drop those that are now empty.
d="$(dirname "$WT")"
while [[ "$d" == "$TOP/worktrees/"* ]] && rmdir "$d" 2>/dev/null; do d="$(dirname "$d")"; done
git worktree prune
git branch -q -D "$BRANCH"
echo "removed worktrees/$BRANCH and branch $BRANCH"

for id in "${TODOS[@]+"${TODOS[@]}"}"; do
  "$PROJ" todo done "$id" || warn "'$PROJ todo done $id' failed; run it by hand"
done

echo
git worktree list
active=$(($(git worktree list --porcelain | grep -c '^worktree ') - 1))
if [[ "$active" -gt 2 ]]; then
  warn "$active active worktrees remain; the WIP cap is 2; land or drop one before starting another"
fi
if git rev-parse -q --verify refs/remotes/origin/main >/dev/null; then
  echo "main is $(git rev-list --count refs/remotes/origin/main..main) commit(s) ahead of origin/main (not pushed)"
else
  echo "no origin/main to compare main against (not pushed)"
fi
