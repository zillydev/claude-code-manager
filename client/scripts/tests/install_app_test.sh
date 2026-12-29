#!/usr/bin/env bash
# install-app.sh into a throwaway INSTALL_DIR with a prebuilt stub bundle (SKIP_BUILD=1) and codesign and mv stubs: it
# refuses an agent session unless CCM_ALLOW_AGENT_INSTALL=1 is set, installs and reports build and commit, replaces in place (including while
# the installed copy runs or starts while the new copy verifies, noting that it stays on the previous build until
# relaunched), refuses another bundle id (the retired Rune bundle's id included), keeps the installed copy through a TERM
# during the swap, notes a leftover Claude Code Manager Rune.app without touching it, leaves the installed copy alone
# when the new one doesn't verify, and builds into client/build whatever BUNDLE_DIR says.
set -euo pipefail

SCRIPT="$(cd "$(dirname "$0")/.." && pwd -P)/install-app.sh"
TMP="$(mktemp -d)"
pid=""
trap '[[ -z "$pid" ]] || kill "$pid" 2>/dev/null; [[ ! -s "$TMP/launched" ]] || kill "$(cat "$TMP/launched")" 2>/dev/null; rm -rf "$TMP"' EXIT
fail() { echo "install_app_test: $*" >&2; exit 1; }

mkdir -p "$TMP/bin" "$TMP/Applications"
# codesign fails for a bundle under CODESIGN_FAIL_UNDER, and under LAUNCH_ON_VERIFY starts the installed app as it
# verifies, as the user opening it mid-install would; mv sends its caller a TERM first under MV_TERMS_CALLER, as a ^C
# mid-swap would; cargo logs the BUNDLE_DIR the build sees and fails.
cat >"$TMP/bin/codesign" <<EOF
#!/usr/bin/env bash
printf '%s\n' "\$*" >>"$TMP/codesign.log"
if [[ -n "\${LAUNCH_ON_VERIFY:-}" ]]; then
  "\$LAUNCH_ON_VERIFY" 60 </dev/null >/dev/null 2>&1 &
  echo \$! >"$TMP/launched"
  sleep 0.2
fi
[[ -z "\${CODESIGN_FAIL_UNDER:-}" || "\${!#}" != "\$CODESIGN_FAIL_UNDER"/* ]]
EOF
cat >"$TMP/bin/mv" <<'EOF'
#!/usr/bin/env bash
[[ -z "${MV_TERMS_CALLER:-}" ]] || kill -TERM "$PPID"
exec /bin/mv "$@"
EOF
cat >"$TMP/bin/cargo" <<EOF
#!/usr/bin/env bash
# own-target.sh asks where each workspace builds: nowhere in the real checkout.
if [[ "\$1" == metadata ]]; then echo "{\"target_directory\": \"$TMP/target/\${PWD##*/}\", \"packages\": []}"; exit; fi
echo "\$1 BUNDLE_DIR=\${BUNDLE_DIR-unset}" >>"$TMP/cargo.log"
exit 99
EOF
cat >"$TMP/bin/xattr" <<EOF
#!/usr/bin/env bash
printf '%s\n' "\$*" >>"$TMP/xattr.log"
exit 1
EOF
chmod +x "$TMP/bin/"*
export PATH="$TMP/bin:$PATH" INSTALL_DIR="$TMP/Applications" SKIP_BUILD=1 APP_SRC="$TMP/src/Claude Code Manager.app"
dest="$INSTALL_DIR/Claude Code Manager.app"

bundle() {
  local plist="$APP_SRC/Contents/Info.plist"
  rm -rf "$APP_SRC"
  mkdir -p "$APP_SRC/Contents/MacOS"
  cp /bin/sleep "$APP_SRC/Contents/MacOS/ClaudeCodeManager"
  plutil -create xml1 "$plist"
  plutil -insert CFBundleIdentifier -string "${3:-dev.zilly.claude-code-manager}" "$plist"
  plutil -insert CFBundleExecutable -string ClaudeCodeManager "$plist"
  plutil -insert CFBundleVersion -string "$1" "$plist"
  plutil -insert CCMCommit -string "$2" "$plist"
}
installed() { plutil -extract "$1" raw -o - "$dest/Contents/Info.plist"; }

bundle 41 aaaaaaa
for name in CLAUDE_CODE_SESSION_ID CLAUDE_CODE_CHILD_SESSION CODEX_THREAD_ID ANTIGRAVITY_CONVERSATION_ID OPENCODE_SESSION_ID CCM_SESSION_ID; do
  # Each alone, so the agent session this test may run in doesn't refuse in its place.
  code=0
  env -u CLAUDE_CODE_SESSION_ID -u CLAUDE_CODE_CHILD_SESSION -u CODEX_THREAD_ID -u ANTIGRAVITY_CONVERSATION_ID -u OPENCODE_SESSION_ID -u CCM_SESSION_ID -u CCM_ALLOW_AGENT_INSTALL \
    "$name=1" "$SCRIPT" >/dev/null 2>"$TMP/err" || code=$?
  [[ "$code" == 4 ]] || fail "an install under $name exits $code, not 4"
  grep -q "($name is set): run via scripts/land.sh on merge" "$TMP/err" || fail "the agent refusal doesn't name $name: $(cat "$TMP/err")"
  [[ ! -e "$dest" ]] || fail "an agent session installed the app"
done
# With CCM_ALLOW_AGENT_INSTALL=1 (as scripts/land.sh passes on merge), an agent session installs cleanly.
env -u CLAUDE_CODE_SESSION_ID -u CLAUDE_CODE_CHILD_SESSION -u CODEX_THREAD_ID -u ANTIGRAVITY_CONVERSATION_ID -u OPENCODE_SESSION_ID -u CCM_SESSION_ID \
  CLAUDE_CODE_SESSION_ID=1 CCM_ALLOW_AGENT_INSTALL=1 "$SCRIPT" >"$TMP/out" || fail "an approved agent install failed"
[[ "$(installed CFBundleVersion)" == 41 ]] || fail "an approved agent install did not write the bundle"
rm -rf "$dest"
unset CLAUDE_CODE_SESSION_ID CLAUDE_CODE_CHILD_SESSION CODEX_THREAD_ID ANTIGRAVITY_CONVERSATION_ID OPENCODE_SESSION_ID CCM_SESSION_ID CCM_ALLOW_AGENT_INSTALL

bundle 42 abc1234
"$SCRIPT" >"$TMP/out" || fail "a first install fails"
grep -q "build 42, commit abc1234" "$TMP/out" || fail "the install doesn't report build and commit: $(cat "$TMP/out")"
grep -qF "open '$dest'" "$TMP/out" || fail "the install doesn't name its launch command: $(cat "$TMP/out")"
[[ "$(installed CFBundleVersion)" == 42 ]] || fail "the bundle isn't installed"
grep -q -- "--verify --strict $INSTALL_DIR/.Claude Code Manager.app.installing." "$TMP/codesign.log" ||
  fail "the copy that goes into place isn't verified: $(cat "$TMP/codesign.log")"

bundle 43 def5678-dirty
"$SCRIPT" >"$TMP/out" || fail "a reinstall fails"
grep -q "build 43, commit def5678-dirty" "$TMP/out" || fail "a reinstall doesn't report the new build: $(cat "$TMP/out")"
[[ "$(installed CCMCommit)" == def5678-dirty ]] || fail "a reinstall didn't replace the bundle"
grep -qF "install-app: open it with: open '$dest'" "$TMP/out" || fail "a reinstall doesn't name its launch command: $(cat "$TMP/out")"
! grep -q "still running" "$TMP/out" || fail "a reinstall while stopped claims the app is still running: $(cat "$TMP/out")"
! grep -q "Rune.app" "$TMP/out" || fail "a note about a Rune bundle that isn't there: $(cat "$TMP/out")"
[[ "$(ls -A "$INSTALL_DIR")" == "Claude Code Manager.app" ]] || fail "a reinstall left files beside the app: $(ls -A "$INSTALL_DIR")"

"$dest/Contents/MacOS/ClaudeCodeManager" 60 &
pid=$!
bundle 44 0000000
"$SCRIPT" >"$TMP/out" || fail "an install over the running app fails"
kill -0 "$pid" 2>/dev/null || fail "an install over the running app ended the running process"
[[ "$(installed CFBundleVersion)" == 44 && "$(installed CCMCommit)" == 0000000 ]] ||
  fail "the running app was not replaced on disk"
grep -qF "still running (pid $pid) on the previous build; quit it with ⌘Q and reopen it with: open '$dest'" "$TMP/out" ||
  fail "an install over a running app doesn't note the relaunch: $(cat "$TMP/out")"
! grep -q "^install-app: open it with:" "$TMP/out" || fail "an install over a running app also printed bare open: $(cat "$TMP/out")"
[[ "$(ls -A "$INSTALL_DIR")" == "Claude Code Manager.app" ]] ||
  fail "an install over a running app left files beside the app: $(ls -A "$INSTALL_DIR")"
grep -qF "will offer Restart" "$TMP/out" || fail "the running app note omits Restart"
kill "$pid"
wait "$pid" 2>/dev/null || true
pid=""

bundle 48 4444444
LAUNCH_ON_VERIFY="$dest/Contents/MacOS/ClaudeCodeManager" "$SCRIPT" >"$TMP/out" ||
  fail "an install while the app starts during verify fails"
launched="$(cat "$TMP/launched")"
kill -0 "$launched" 2>/dev/null || fail "an app started during verify did not stay alive"
[[ "$(installed CFBundleVersion)" == 48 ]] || fail "an install while the app started during verify didn't replace the bundle"
grep -qF "still running (pid $launched) on the previous build" "$TMP/out" ||
  fail "an app started during verify wasn't noted as running: $(cat "$TMP/out")"
kill "$launched"
wait "$launched" 2>/dev/null || true
rm -f "$TMP/launched"
[[ "$(ls -A "$INSTALL_DIR")" == "Claude Code Manager.app" ]] ||
  fail "an install while the app started during verify left files beside the app: $(ls -A "$INSTALL_DIR")"

bundle 49 5555555
code=0; MV_TERMS_CALLER=1 "$SCRIPT" >/dev/null 2>"$TMP/err" || code=$?
[[ -d "$dest" ]] || fail "a TERM during the swap left no $dest (exit $code): $(ls -A "$INSTALL_DIR")"
[[ "$code" == 0 && "$(installed CFBundleVersion)" == 49 ]] || fail "a TERM during the swap broke the install (exit $code): $(cat "$TMP/err")"
[[ "$(ls -A "$INSTALL_DIR")" == "Claude Code Manager.app" ]] || fail "a TERM during the swap left files beside the app: $(ls -A "$INSTALL_DIR")"
bundle 43 def5678-dirty
"$SCRIPT" >/dev/null || fail "a reinstall of build 43 fails"

bundle 45 1111111 com.zillydev.claude-code-manager.rune
code=0; "$SCRIPT" >/dev/null 2>&1 || code=$?
[[ "$code" == 1 && "$(installed CFBundleVersion)" == 43 ]] || fail "the retired Rune bundle was installed as Claude Code Manager.app"

retired="$INSTALL_DIR/Claude Code Manager Rune.app"
mkdir -p "$retired/Contents"
bundle 47 3333333
"$SCRIPT" >"$TMP/out" || fail "an install beside a leftover Rune bundle fails"
grep -qF "$retired is still there; remove it once you run this app" "$TMP/out" || fail "no note about the leftover Rune bundle: $(cat "$TMP/out")"
[[ -d "$retired/Contents" && "$(installed CFBundleVersion)" == 47 ]] || fail "the leftover Rune bundle was touched or the install failed"
rm -rf "$retired"
bundle 43 def5678-dirty
"$SCRIPT" >/dev/null || fail "a reinstall of build 43 fails"

bundle 46 2222222
code=0; CODESIGN_FAIL_UNDER="$INSTALL_DIR" "$SCRIPT" >/dev/null 2>&1 || code=$?
[[ "$code" == 1 && "$(installed CFBundleVersion)" == 43 ]] || fail "a bundle that doesn't verify in place replaced the installed one"
[[ "$(ls -A "$INSTALL_DIR")" == "Claude Code Manager.app" ]] || fail "a failed verify left files beside the app: $(ls -A "$INSTALL_DIR")"

code=0
(
  # bundle-app.sh refuses to build under any of these; its own checks run before cargo, so cargo's stub is the build.
  for name in SKIP_BUILD CCM_SKIP_TEARDOWN RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_BUILD_TARGET \
    $(compgen -e | grep -E '^CARGO_PROFILE_|^CARGO_TARGET_.*_RUSTFLAGS$' || true); do
    unset "$name"
  done
  BUNDLE_DIR="$TMP/elsewhere" exec "$SCRIPT"
) >/dev/null 2>&1 || code=$?
[[ "$code" == 1 && "$(head -1 "$TMP/cargo.log")" == "test BUNDLE_DIR=unset" ]] ||
  fail "standalone install didn't run teardown tests in client/build (exit $code): $(cat "$TMP/cargo.log" 2>/dev/null)"
[[ "$(installed CFBundleVersion)" == 43 ]] || fail "a failed build replaced the installed app"

# CCM_SKIP_TEARDOWN=1 passes through to bundle-app.sh, skipping cargo test and going straight to cargo build.
rm -f "$TMP/cargo.log"
code=0
(
  for name in SKIP_BUILD RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_BUILD_TARGET \
    $(compgen -e | grep -E '^CARGO_PROFILE_|^CARGO_TARGET_.*_RUSTFLAGS$' || true); do
    unset "$name"
  done
  CCM_SKIP_TEARDOWN=1 BUNDLE_DIR="$TMP/elsewhere" exec "$SCRIPT"
) >/dev/null 2>&1 || code=$?
[[ "$code" == 1 && "$(cat "$TMP/cargo.log")" == $'build BUNDLE_DIR=unset\nbuild BUNDLE_DIR=unset' ]] ||
  fail "CCM_SKIP_TEARDOWN=1 did not pass through to skip teardown tests (exit $code): $(cat "$TMP/cargo.log" 2>/dev/null)"
[[ "$(installed CFBundleVersion)" == 43 ]] || fail "a failed CCM_SKIP_TEARDOWN build replaced the installed app"

code=0; INSTALL_DIR="$TMP/missing" "$SCRIPT" >/dev/null 2>&1 || code=$?
[[ "$code" == 1 ]] || fail "a missing INSTALL_DIR exits $code, not 1"
bundle 50 6666666
export UPDATE_TEST="$TMP"
: >"$TMP/xattr.log"
cat >"$APP_SRC/Contents/MacOS/ClaudeCodeManager" <<'EOF'
#!/usr/bin/env bash
set -eu
case "$1" in
  --stage-warm)
    [[ "$(wc -l <"$UPDATE_TEST/xattr.log")" -eq 3 ]] || exit 1
    echo "$0" >"$UPDATE_TEST/warm"
    exit 1 ;;
  --swap-bundle)
    [[ $# -eq 4 && "$0" == "$2/Contents/MacOS/ClaudeCodeManager" && "$3" == "$INSTALL_DIR/Claude Code Manager.app" ]]
    [[ "$4" == "$INSTALL_DIR/.Claude Code Manager.app.replaced."* ]]
    [[ -s "$UPDATE_TEST/warm" && -s "$UPDATE_TEST/helper" ]]
    [[ -z "${FAIL_SWAP:-}" ]] || exit 1
    /bin/mv "$3" "$4"
    /bin/mv "$2" "$3"
    echo "$2" >"$UPDATE_TEST/swapped" ;;
  *) exit 1 ;;
esac
EOF
cat >"$APP_SRC/Contents/MacOS/ccm" <<'EOF'
#!/usr/bin/env bash
[[ "$1" == --version ]] && echo "$0" >"$UPDATE_TEST/helper"
EOF
chmod +x "$APP_SRC/Contents/MacOS/"*
"$SCRIPT" >"$TMP/out" || fail "failed warm or missing quarantine blocked the native swap"
[[ -s "$TMP/swapped" && "$(installed CFBundleVersion)" == 50 ]] || fail "the installer skipped the supported native swap"
stage="$(cat "$TMP/swapped")"
[[ "$(cat "$TMP/warm")" == "$stage/Contents/MacOS/ClaudeCodeManager" && "$(cat "$TMP/helper")" == "$stage/Contents/MacOS/ccm" ]] ||
  fail "the installer must warm both staged executables"
for path in "$stage" "$stage/Contents/MacOS/ClaudeCodeManager" "$stage/Contents/MacOS/ccm"; do
  grep -Fxq -- "-d com.apple.quarantine $path" "$TMP/xattr.log" || fail "no quarantine removal on $path"
done
plutil -replace CFBundleVersion -string 51 "$APP_SRC/Contents/Info.plist"
if FAIL_SWAP=1 "$SCRIPT" >"$TMP/out" 2>&1; then fail "a native swap failure fell through to mv"; fi
[[ "$(installed CFBundleVersion)" == 50 && "$(ls -A "$INSTALL_DIR")" == "Claude Code Manager.app" ]] ||
  fail "a failed swap must preserve the destination and clean staging"
echo "install_app_test: ok"
