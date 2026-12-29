#!/usr/bin/env bash
# client/scripts/install-app.sh: builds client/build/Claude Code Manager.app (bundle-app.sh) and installs it as
# $INSTALL_DIR/Claude Code Manager.app (default /Applications). The new bundle is copied beside the old one, verified
# there and swapped in, so a failed copy or verification leaves the installed app as it was. Replacing a running copy
# leaves the running process on the previous build until relaunched. SKIP_BUILD=1 installs APP_SRC (default the last
# build) without building. Refuses unapproved agent runs unless CCM_ALLOW_AGENT_INSTALL=1 is set (as scripts/land.sh
# does, which also passes CCM_SKIP_TEARDOWN=1 through to bundle-app.sh).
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

if [[ -z "${CCM_ALLOW_AGENT_INSTALL:-}" ]]; then
  for name in CLAUDE_CODE_SESSION_ID CLAUDE_CODE_CHILD_SESSION CODEX_THREAD_ID ANTIGRAVITY_CONVERSATION_ID OPENCODE_SESSION_ID CCM_SESSION_ID; do
    [[ -z "${!name+set}" ]] ||
      fail "refusing to install ($name is set): run via scripts/land.sh on merge" 4
  done
fi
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
app="$new/Contents/MacOS/ClaudeCodeManager"
helper="$new/Contents/MacOS/ccm"
for path in "$new" "$app" "$helper"; do
  xattr -d com.apple.quarantine "$path" 2>/dev/null || true
done

# An older desktop binary can open a window on an unknown flag. Check for the handler before invoking it.
if [[ -x "$app" ]] && grep -aqF -- '--stage-warm' "$app"; then
  perl -e 'alarm 5; exec @ARGV' "$app" --stage-warm </dev/null >/dev/null 2>&1 &
  warm_pid=$!
  perl -e 'alarm 5; exec @ARGV' "$helper" --version </dev/null >/dev/null 2>&1 &
  helper_pid=$!
  wait "$warm_pid" 2>/dev/null || true
  wait "$helper_pid" 2>/dev/null || true
fi
old_exe=""
if [[ -d "$dest" ]]; then
  exe="$(plist_value "$dest" CFBundleExecutable)"
  old_exe="$dest/Contents/MacOS/${exe:-ClaudeCodeManager}"
fi
# Both fallbacks have a two-rename window. The native helper consumes new and leaves any displaced bundle at old.
[[ ! -e "$old" ]] || fail "backup path already exists: $old"
trap '' INT TERM
if [[ -x "$app" ]] && grep -aqF -- '--swap-bundle' "$app"; then
  "$app" --swap-bundle "$new" "$dest" "$old" || fail "could not swap the verified bundle into place"
  [[ ! -e "$new" && -d "$dest" ]] || fail "incomplete bundle swap"
elif [[ -e "$dest" ]]; then
  mv "$dest" "$old"
  mv "$new" "$dest" || { mv "$old" "$dest"; fail "could not move the new bundle into place; the old one is back"; }
else
  mv "$new" "$dest"
fi
trap - INT TERM
rm -rf "$old"

echo "install-app: installed $dest: build $(plist_value "$dest" CFBundleVersion), commit $(plist_value "$dest" CCMCommit)"
pids="$(running_pids "$old_exe")"
if [[ -n "$pids" ]]; then
  echo "install-app: the running app will offer Restart."
  echo "install-app: manual alternative while $dest is still running (pid $pids) on the previous build; quit it with ⌘Q and reopen it with: open '$dest'"
else
  echo "install-app: open it with: open '$dest'"
fi
[[ ! -e "$INSTALL_DIR/$RETIRED" ]] ||
  echo "install-app: note: $INSTALL_DIR/$RETIRED is still there; remove it once you run this app"
