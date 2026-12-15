#!/usr/bin/env bash
# client/scripts/install-app.sh: builds client/build/Claude Code Manager.app (bundle-app.sh) and installs it as
# $INSTALL_DIR/Claude Code Manager.app (default /Applications). The new bundle is copied beside the old one, verified
# there and swapped in, so a failed copy or verification leaves the installed app as it was. Replacing a running copy
# leaves the running process on the previous build until relaunched. SKIP_BUILD=1 installs APP_SRC (default the last
# build) without building. It writes the user's Applications folder, so only the user's own terminal runs it.
set -euo pipefail

SCRIPTS="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
BUNDLE_ID="dev.zilly.claude-code-manager"
INSTALL_DIR="${INSTALL_DIR:-/Applications}"
APP_SRC="${APP_SRC:-$(cd "$SCRIPTS/.." && pwd -P)/build/Claude Code Manager.app}"
NAME="Claude Code Manager.app"
# The bundle this one replaced under another name and bundle id; only ever mentioned, never touched.
RETIRED="Claude Code Manager Rune.app"
dest="$INSTALL_DIR/$NAME"

fail() {
  echo "install-app: $1" >&2
  exit "${2:-1}"
}

# A key of a bundle's Info.plist, or nothing when the bundle or key is missing.
plist_value() {
  plutil -extract "$2" raw -o - "$1/Contents/Info.plist" 2>/dev/null || true
}

# The pids running the installed bundle's executable. Anchored at argv[0], so a shell whose command line merely mentions
# the path does not count; pgrep never lists itself.
running_pids() {
  local exe="$1" pattern pids
  [[ -n "$exe" ]] || return 0
  pattern="$(printf '%s' "$exe" | sed 's/[][\.*^$+?(){}|]/\\&/g')"
  pids="$(pgrep -f "^$pattern( |\$)" | tr '\n' ' ' || true)"
  printf '%s' "${pids% }"
}

for name in CLAUDE_CODE_SESSION_ID CLAUDE_CODE_CHILD_SESSION CODEX_THREAD_ID; do
  [[ -z "${!name+set}" ]] ||
    fail "refusing to install ($name is set): only the user's own terminal installs into $INSTALL_DIR; agents run make build-client-app" 4
done
[[ -d "$INSTALL_DIR" && -w "$INSTALL_DIR" ]] || fail "$INSTALL_DIR is not a folder you can write to"
# APP_SRC names client/build, so the build goes there whatever BUNDLE_DIR the caller exports.
[[ -n "${SKIP_BUILD:-}" ]] || env -u BUNDLE_DIR "$SCRIPTS/bundle-app.sh"

[[ "$(plist_value "$APP_SRC" CFBundleIdentifier)" == "$BUNDLE_ID" ]] || fail "$APP_SRC is not a $BUNDLE_ID bundle"

new="$INSTALL_DIR/.$NAME.installing.$$"
old="$INSTALL_DIR/.$NAME.replaced.$$"
trap 'rm -rf "$new"' EXIT
rm -rf "$new"
ditto "$APP_SRC" "$new"
codesign --verify --strict "$new" || fail "$APP_SRC does not verify; rebuild it (make build-client-app)"
old_exe=""
if [[ -d "$dest" ]]; then
  exe="$(plist_value "$dest" CFBundleExecutable)"
  old_exe="$dest/Contents/MacOS/${exe:-ClaudeCodeManager}"
fi
if [[ -e "$dest" ]]; then
  # A ^C or TERM between the two moves would leave no app at $dest, so both run with INT and TERM ignored.
  trap '' INT TERM
  mv "$dest" "$old"
  mv "$new" "$dest" || { mv "$old" "$dest"; fail "could not move the new bundle into place; the old one is back"; }
  trap - INT TERM
  rm -rf "$old"
else
  mv "$new" "$dest"
fi

echo "install-app: installed $dest: build $(plist_value "$dest" CFBundleVersion), commit $(plist_value "$dest" CCMCommit)"
pids="$(running_pids "$old_exe")"
if [[ -n "$pids" ]]; then
  echo "install-app: note: $dest is still running (pid $pids) on the previous build; quit it with ⌘Q and reopen it with: open '$dest'"
else
  echo "install-app: open it with: open '$dest'"
fi
[[ ! -e "$INSTALL_DIR/$RETIRED" ]] ||
  echo "install-app: note: $INSTALL_DIR/$RETIRED is still there; remove it once you run this app"
