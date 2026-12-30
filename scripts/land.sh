#!/usr/bin/env bash
# Land worktrees/<branch> on main as one squash commit, remove the worktree and branch, close its todos, then ship:
# push main to origin, rebuild ccm when CCM_SOURCES changed, and run install-app.sh when APP_SOURCES changed.
# Pass --no-ship on intermediate branches in a multi-branch batch so the final land pushes and installs once for the
# whole batch (diffed against origin/main before pushing). Holds <git common dir>/land.lock end to end.
# In a space, where this repo is <space>/repos/<id> and its worktrees are in workspaces, `ccm repo land` squashes, pushes
# and cleans up, `ccm todo` closes the todos, and --no-ship defers only the installs.
set -euo pipefail

CCM="${CCM:-ccm}"
# Skills go live through their symlinks on landing; ccm needs `cargo install` when any path dependency or skill changes.
CCM_SOURCES=(crates/cli crates/core crates/query crates/orch client/crates/ccm-core client/crates/ccm-domain
  Cargo.toml Cargo.lock client/Cargo.toml skills/session-read skills/session-run)
# Paths whose changes require rebuilding and reinstalling Claude Code Manager.app.
APP_SOURCES=(client crates/core crates/query crates/orch Cargo.toml Cargo.lock)

usage() {
  echo 'usage: scripts/land.sh <branch> "<commit message>" [--todo <id> ...] [--no-ship]' >&2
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
NO_SHIP=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --todo)
      [[ $# -ge 2 && -n "$2" && "$2" != -* ]] || usage
      TODOS+=("$2")
      shift 2
      ;;
    --no-ship)
      NO_SHIP=1
      shift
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
SPACE=""
main_copy='^(.*)/repos/[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}$'
if [[ "$TOP" =~ $main_copy && -d "${BASH_REMATCH[1]}/w" ]]; then SPACE="${BASH_REMATCH[1]}"; fi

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
on_exit() {
  if [[ -n "$main_before" && -z "$landed" ]]; then
    git reset -q --hard "$main_before"
    rm -f "$(git rev-parse --path-format=absolute --git-dir)/SQUASH_MSG"
  fi
  rm -rf "$LOCK"
}
trap on_exit EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
echo "$$ $BRANCH" >"$LOCK/holder"

[[ -z "$(git status --porcelain --untracked-files=all)" ]] || die "the main checkout has uncommitted or untracked changes"

# A landing origin accepted and ccm did not finish: its journal names the branch, and only ccm can check the rest.
PENDING=""
if [[ -n "$SPACE" ]]; then
  PENDING="$(grep -lF -e "\"branch\":\"$BRANCH\"" -e "\"branch\": \"$BRANCH\"" "$SPACE"/w/*.land.json 2>/dev/null | head -1 || true)"
fi
if [[ -n "$PENDING" ]]; then
  WORKSPACE="${PENDING%.land.json}"
  DIR="$(sed -n 's/.*"dir": *"\([^"]*\)".*/\1/p' "$PENDING" | head -1)"
elif [[ -n "$SPACE" ]]; then
  WT="$(git worktree list --porcelain | awk -v b="branch refs/heads/$BRANCH" '/^worktree /{p=substr($0,10)} $0==b{print p}')"
  [[ "$WT" == "$SPACE"/w/*/worktrees/* && -d "$WT" ]] || die "no workspace in $SPACE has $BRANCH open"
  AT="$WT"
  WORKSPACE="${WT%/worktrees/*}"
  DIR="$(basename "$WT")"
  git fetch -q origin main || die "could not fetch origin"
  git merge-base --is-ancestor refs/remotes/origin/main "refs/heads/$BRANCH" ||
    die "main has moved on origin since $BRANCH was rebased; rebase it on origin/main in its worktree, rerun its gates, then land it"
else
  WT="$TOP/worktrees/$BRANCH"
  AT="worktrees/$BRANCH"
fi
if [[ -z "$PENDING" ]]; then
  [[ -d "$WT" ]] || die "no worktree at $AT"
  WT="$(real "$WT")"
  [[ "$(git -C "$WT" rev-parse --show-toplevel 2>/dev/null || true)" == "$WT" ]] ||
    die "$AT is not a git worktree"
  [[ "$(real "$(git -C "$WT" rev-parse --path-format=absolute --git-common-dir)")" == "$(real "$(git rev-parse --path-format=absolute --git-common-dir)")" ]] ||
    die "$AT belongs to another repository"
  [[ "$(git -C "$WT" symbolic-ref --short -q HEAD || true)" == "$BRANCH" ]] ||
    die "$AT is not on branch $BRANCH"
  [[ -z "$(git -C "$WT" status --porcelain --untracked-files=all)" ]] ||
    die "$AT has uncommitted or untracked changes"
  # `git worktree lock` marks its admin dir with a `locked` file, and `git worktree remove` then refuses it.
  [[ ! -e "$(git -C "$WT" rev-parse --path-format=absolute --git-dir)/locked" ]] ||
    die "$AT is locked; unlock it with 'git worktree unlock $AT' first"
  [[ "$(git rev-list --count "main..refs/heads/$BRANCH")" -gt 0 ]] || die "$BRANCH has no commits that main lacks"
  # Its gates ran on the branch as it stands, so main must be in it: a squash onto a main that moved since lands a tree
  # nothing verified.
  git merge-base --is-ancestor main "refs/heads/$BRANCH" ||
    die "main has moved since $BRANCH was rebased; rebase it on main in its worktree, rerun its gates, then land it"
  # With main in the branch, the squash's result is the branch's own tree.
  [[ "$(git rev-parse "refs/heads/$BRANCH^{tree}")" != "$(git rev-parse 'main^{tree}')" ]] ||
    die "squashing $BRANCH into main changes nothing"
fi

# The last commit whose installs ran. `ccm repo land` pushes every landing, so origin cannot tell.
SHIP_BASE=refs/land/ship-base
if [[ -n "$SPACE" ]]; then
  git rev-parse -q --verify "$SHIP_BASE" >/dev/null || git update-ref "$SHIP_BASE" HEAD
  (cd "$WORKSPACE" && "$CCM" repo land "$DIR" -m "$MSG") >/dev/null || {
    [[ ! -e "$WORKSPACE.land.json" ]] || die "origin accepted $BRANCH, but '$CCM repo land' did not finish (see above); fix that and run this again with the same arguments"
    die "'$CCM repo land $DIR' failed (see above); main is unchanged"
  }
  echo "landed $BRANCH on main and origin/main as $(git log -1 --format='%h %s')"
else
  main_before="$(git rev-parse HEAD)"
  git merge --squash -q "refs/heads/$BRANCH" >/dev/null || die "squash-merging $BRANCH failed; main is unchanged"
  if git diff --cached --quiet; then die "squashing $BRANCH into main changes nothing"; fi
  git commit -q -m "$MSG" || die "the commit failed (see the hook output above); main is unchanged"
  landed=1
  echo "landed $BRANCH on main as $(git log -1 --format='%h %s')"

  git worktree remove "$WT" || die "committed, but could not remove $AT; remove it and delete $BRANCH by hand"
  # A slashed branch leaves its parent dirs (worktrees/fix for fix/x); drop those that are now empty.
  d="$(dirname "$WT")"
  while [[ "$d" == "$TOP/worktrees/"* ]] && rmdir "$d" 2>/dev/null; do d="$(dirname "$d")"; done
  git worktree prune
  git branch -q -D "$BRANCH"
  echo "removed $AT and branch $BRANCH"
fi

for id in "${TODOS[@]+"${TODOS[@]}"}"; do
  (
    if [[ -n "$SPACE" ]]; then cd "$WORKSPACE" || exit 1; fi
    "$CCM" todo done "$id"
  ) || warn "'$CCM todo done $id' failed; run it by hand"
done

if [[ -n "$NO_SHIP" ]]; then
  echo
  git worktree list
  if [[ -n "$SPACE" ]]; then
    echo "installs deferred with --no-ship"
  elif git rev-parse -q --verify refs/remotes/origin/main >/dev/null; then
    echo "main is $(git rev-list --count refs/remotes/origin/main..main) commit(s) ahead of origin/main (push and install deferred with --no-ship)"
  else
    echo "push and install deferred with --no-ship"
  fi
  exit 0
fi

# Inspect every unpushed commit (origin/main..HEAD) so a batch using --no-ship on earlier lands still rebuilds what they touched.
ship_base="$main_before"
if [[ -n "$SPACE" ]]; then
  ship_base="$(git rev-parse "$SHIP_BASE")"
elif git rev-parse -q --verify refs/remotes/origin/main >/dev/null &&
  git merge-base --is-ancestor refs/remotes/origin/main HEAD; then
  ship_base="$(git rev-parse refs/remotes/origin/main)"
fi

ccm_touched=""
for s in "${CCM_SOURCES[@]}"; do
  git diff --quiet "$ship_base" HEAD -- "$s" || ccm_touched+="$s "
done
app_touched=""
for s in "${APP_SOURCES[@]}"; do
  git diff --quiet "$ship_base" HEAD -- "$s" || app_touched+="$s "
done

if [[ -n "$SPACE" ]]; then
  :
elif git remote get-url origin >/dev/null 2>&1; then
  git push origin main || die "landed on main, but 'git push origin main' failed"
  echo "pushed main to origin/main"
else
  echo "no origin remote; skipped push"
fi

# Install the app first when both changed: bundle-app.sh builds ccm-app and ccm in parallel under their own
# toolchains, so cargo install reuses the fresh target/release/ccm instead of compiling ccm twice.
if [[ -n "$app_touched" && -x "$TOP/client/scripts/install-app.sh" ]]; then
  echo "land: installing Claude Code Manager.app (changed: ${app_touched% })"
  CCM_ALLOW_AGENT_INSTALL=1 CCM_SKIP_TEARDOWN=1 "$TOP/client/scripts/install-app.sh" || die "landed and pushed, but installing the app failed"
fi

if [[ -n "$ccm_touched" ]]; then
  echo "land: rebuilding ccm (changed: ${ccm_touched% })"
  cargo install --path "$TOP/crates/cli" --locked || die "landed and pushed, but rebuilding ccm failed"
fi
if [[ -n "$SPACE" ]]; then git update-ref "$SHIP_BASE" HEAD; fi

echo
git worktree list
