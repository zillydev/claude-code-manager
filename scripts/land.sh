#!/usr/bin/env bash
# Land worktrees/<branch> on main as one squash commit, then remove the worktree and branch and close its todos.
# Run from the main checkout only after the user said "merge". Never pushes. The branch must already hold main (rebased
# and verified on it), and one land at a time holds the repo's land lock (<git common dir>/land.lock) from its first
# check through its cleanup, so two landers never both pass the checks and merge onto main.
set -euo pipefail

PROJ="${PROJ:-proj}"
# Skills go live through their symlinks on landing, `ccm` only on `cargo install`: a land touching these (crates/cli's
# path deps per `cargo tree`, their manifests and lockfile, the skills that call it) warns until `ccm` is rebuilt.
CCM_SOURCES=(crates/cli crates/core crates/query crates/orch client/crates/ccm-core client/crates/ccm-domain
  Cargo.toml Cargo.lock client/Cargo.toml skills/session-read skills/session-run)

usage() {
  echo 'usage: scripts/land.sh <branch> "<commit message>" [--todo <id> ...]' >&2
  exit 2
}
die() { printf 'land: %s\n' "$*" >&2; exit 1; }
warn() { printf 'land: warning: %s\n' "$*" >&2; }
real() { (cd "$1" && pwd -P); }
# Unconditional: neither an mtime nor `ccm --version` tells which tree the installed binary was built from.
ccm_skew_warning() {
  {
    echo
    echo "================================================================================"
    echo "land: WARNING: this land changed ccm's sources or skills; the installed ccm lacks it until rebuilt"
    echo "  changed: ${ccm_touched% }"
    echo "  the symlinked skills now direct agents to this main's ccm; rebuild it before they run:"
    echo "    cargo install --path \"$TOP/crates/cli\" --locked"
    echo "================================================================================"
  } >&2
}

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

# mkdir is atomic: the one lander that makes it holds main until it exits. A holder killed outright leaves it behind.
LOCK="$(git rev-parse --path-format=absolute --git-common-dir)/land.lock"
if ! mkdir "$LOCK" 2>/dev/null; then
  holder="$(cat "$LOCK/holder" 2>/dev/null || true)"
  pid="${holder%% *}"
  if [[ -n "$pid" ]] && ! kill -0 "$pid" 2>/dev/null; then
    die "a land that is gone (${holder:-no holder}) left $LOCK; remove it if no land.sh runs, then run this again"
  fi
  die "another land.sh holds main (${holder:-no holder yet}, $LOCK); run this again once it finishes"
fi
# From the squash until its commit lands, any exit (a refusal, a failed hook, ^C or TERM mid-hook) resets main to where it
# was; main was clean, so the reset drops only the squash and whatever a hook staged. The lock goes last.
main_before=""
landed=""
ccm_touched=""
# The skew warning prints last, so it stays on screen even when a cleanup step after the commit fails.
on_exit() {
  if [[ -n "$main_before" && -z "$landed" ]]; then
    git reset -q --hard "$main_before"
    rm -f "$(git rev-parse --path-format=absolute --git-dir)/SQUASH_MSG"
  fi
  rm -rf "$LOCK"
  [[ -z "$ccm_touched" ]] || ccm_skew_warning || true
}
trap on_exit EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
echo "$$ $BRANCH" >"$LOCK/holder"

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
# Its gates ran on the branch as it stands, so main must be in it: a squash onto a main that moved since lands a tree
# nothing verified.
git merge-base --is-ancestor main "refs/heads/$BRANCH" ||
  die "main has moved since $BRANCH was rebased; rebase it on main in its worktree, rerun its gates, then land it"
# With main in the branch, the squash's result is the branch's own tree.
[[ "$(git rev-parse "refs/heads/$BRANCH^{tree}")" != "$(git rev-parse 'main^{tree}')" ]] ||
  die "squashing $BRANCH into main changes nothing"

main_before="$(git rev-parse HEAD)"
git merge --squash -q "refs/heads/$BRANCH" >/dev/null || die "squash-merging $BRANCH failed; main is unchanged"
if git diff --cached --quiet; then die "squashing $BRANCH into main changes nothing"; fi
git commit -q -m "$MSG" || die "the commit failed (see the hook output above); main is unchanged"
landed=1
echo "landed $BRANCH on main as $(git log -1 --format='%h %s')"
for s in "${CCM_SOURCES[@]}"; do
  git diff --quiet "$main_before" HEAD -- "$s" || ccm_touched+="$s "
done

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
if git rev-parse -q --verify refs/remotes/origin/main >/dev/null; then
  echo "main is $(git rev-list --count refs/remotes/origin/main..main) commit(s) ahead of origin/main (not pushed)"
else
  echo "no origin/main to compare main against (not pushed)"
fi
