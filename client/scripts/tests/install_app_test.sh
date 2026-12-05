#!/usr/bin/env bash
# install-app.sh into a throwaway INSTALL_DIR with a prebuilt fake bundle (SKIP_BUILD=1) and a codesign stub: it
# refuses an agent session, installs and reports build and commit, replaces in place, refuses while the installed copy
# runs or for another bundle (the Tauri app's id included), leaves the installed copy alone when the new one doesn't
# verify, and builds into client/build whatever BUNDLE_DIR says.
set -euo pipefail

SCRIPT="$(cd "$(dirname "$0")/.." && pwd -P)/install-app.sh"
TMP="$(mktemp -d)"
pid=""
trap '[[ -z "$pid" ]] || kill "$pid" 2>/dev/null; rm -rf "$TMP"' EXIT
fail() { echo "install_app_test: $*" >&2; exit 1; }

mkdir -p "$TMP/bin" "$TMP/Applications"
# codesign fails for a bundle under CODESIGN_FAIL_UNDER; cargo logs the BUNDLE_DIR the build sees and fails.
cat >"$TMP/bin/codesign" <<EOF
#!/usr/bin/env bash
printf '%s\n' "\$*" >>"$TMP/codesign.log"
[[ -z "\${CODESIGN_FAIL_UNDER:-}" || "\${!#}" != "\$CODESIGN_FAIL_UNDER"/* ]]
EOF
cat >"$TMP/bin/cargo" <<EOF
#!/usr/bin/env bash
echo "BUNDLE_DIR=\${BUNDLE_DIR-unset}" >>"$TMP/cargo.log"
exit 99
EOF
chmod +x "$TMP/bin/"*
export PATH="$TMP/bin:$PATH" INSTALL_DIR="$TMP/Applications" SKIP_BUILD=1 APP_SRC="$TMP/src/Claude Code Manager Rune.app"
dest="$INSTALL_DIR/Claude Code Manager Rune.app"

bundle() {
  local plist="$APP_SRC/Contents/Info.plist"
  rm -rf "$APP_SRC"
  mkdir -p "$APP_SRC/Contents/MacOS"
  cp /bin/sleep "$APP_SRC/Contents/MacOS/ClaudeCodeManagerRune"
  plutil -create xml1 "$plist"
  plutil -insert CFBundleIdentifier -string "${3:-com.zillydev.claude-code-manager.rune}" "$plist"
  plutil -insert CFBundleExecutable -string ClaudeCodeManagerRune "$plist"
  plutil -insert CFBundleVersion -string "$1" "$plist"
  plutil -insert CCMCommit -string "$2" "$plist"
}
installed() { plutil -extract "$1" raw -o - "$dest/Contents/Info.plist"; }

bundle 41 aaaaaaa
for name in CLAUDE_CODE_SESSION_ID CLAUDE_CODE_CHILD_SESSION; do
  code=0; env "$name=1" "$SCRIPT" >/dev/null 2>"$TMP/err" || code=$?
  [[ "$code" == 4 ]] || fail "an install under $name exits $code, not 4"
  grep -q "only the user's own terminal" "$TMP/err" || fail "the agent refusal doesn't say why: $(cat "$TMP/err")"
  [[ ! -e "$dest" ]] || fail "an agent session installed the app"
done
unset CLAUDE_CODE_SESSION_ID CLAUDE_CODE_CHILD_SESSION

bundle 42 abc1234
"$SCRIPT" >"$TMP/out" || fail "a first install fails"
grep -q "build 42, commit abc1234" "$TMP/out" || fail "the install doesn't report build and commit: $(cat "$TMP/out")"
grep -qF "open '$dest'" "$TMP/out" || fail "the install doesn't name its launch command: $(cat "$TMP/out")"
[[ "$(installed CFBundleVersion)" == 42 ]] || fail "the bundle isn't installed"
grep -q -- "--verify --strict $INSTALL_DIR/.Claude Code Manager Rune.app.installing." "$TMP/codesign.log" ||
  fail "the copy that goes into place isn't verified: $(cat "$TMP/codesign.log")"

bundle 43 def5678-dirty
"$SCRIPT" >"$TMP/out" || fail "a reinstall fails"
grep -q "build 43, commit def5678-dirty" "$TMP/out" || fail "a reinstall doesn't report the new build: $(cat "$TMP/out")"
[[ "$(installed CCMCommit)" == def5678-dirty ]] || fail "a reinstall didn't replace the bundle"
[[ "$(ls -A "$INSTALL_DIR")" == "Claude Code Manager Rune.app" ]] || fail "a reinstall left files beside the app: $(ls -A "$INSTALL_DIR")"

"$dest/Contents/MacOS/ClaudeCodeManagerRune" 60 &
pid=$!
bundle 44 0000000
code=0; "$SCRIPT" >/dev/null 2>"$TMP/err" || code=$?
[[ "$code" == 3 ]] || fail "an install over the running app exits $code, not 3"
grep -q "quit it with ⌘Q first" "$TMP/err" || fail "the refusal doesn't say to quit the app: $(cat "$TMP/err")"
[[ "$(installed CFBundleVersion)" == 43 ]] || fail "the running app was replaced"
kill "$pid"
wait "$pid" 2>/dev/null || true
pid=""

bundle 45 1111111 dev.zilly.claude-code-manager
code=0; "$SCRIPT" >/dev/null 2>&1 || code=$?
[[ "$code" == 1 && "$(installed CFBundleVersion)" == 43 ]] || fail "the Tauri app's bundle was installed as the Rune app"

bundle 46 2222222
code=0; CODESIGN_FAIL_UNDER="$INSTALL_DIR" "$SCRIPT" >/dev/null 2>&1 || code=$?
[[ "$code" == 1 && "$(installed CFBundleVersion)" == 43 ]] || fail "a bundle that doesn't verify in place replaced the installed one"
[[ "$(ls -A "$INSTALL_DIR")" == "Claude Code Manager Rune.app" ]] || fail "a failed verify left files beside the app: $(ls -A "$INSTALL_DIR")"

code=0
(
  # bundle-app.sh refuses to build under any of these; its own checks run before cargo, so cargo's stub is the build.
  for name in SKIP_BUILD RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_BUILD_TARGET \
    $(compgen -e | grep -E '^CARGO_PROFILE_|^CARGO_TARGET_.*_RUSTFLAGS$' || true); do
    unset "$name"
  done
  BUNDLE_DIR="$TMP/elsewhere" exec "$SCRIPT"
) >/dev/null 2>&1 || code=$?
[[ "$code" == 1 && "$(head -1 "$TMP/cargo.log")" == BUNDLE_DIR=unset ]] ||
  fail "the build doesn't go to client/build under BUNDLE_DIR (exit $code): $(cat "$TMP/cargo.log" 2>/dev/null)"
[[ "$(installed CFBundleVersion)" == 43 ]] || fail "a failed build replaced the installed app"

code=0; INSTALL_DIR="$TMP/missing" "$SCRIPT" >/dev/null 2>&1 || code=$?
[[ "$code" == 1 ]] || fail "a missing INSTALL_DIR exits $code, not 1"
echo "install_app_test: ok"
