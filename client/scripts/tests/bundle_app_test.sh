#!/usr/bin/env bash
# bundle-app.sh on a scratch copy of the files it reads, with cargo and codesign stubbed and a stand-in release binary
# that cargo reports building outside any target/release: the bundle's identity, executable (the one cargo reported),
# icon and claude-code-manager:// and ccm:// schemes, and each refusal (an argument, a build-flag override in the
# environment or a cargo config, a missing icon, a quit path missing orderly_exit or the backend's shutdown, teardown tests
# that did not all pass, no executable in cargo's report, and a binary that lacks or skips the headless guard) stopping it
# before a bundle exists. A BUNDLE_DIR in an Applications folder (named, through a link, a firmlink or another case, or
# the user's own) or holding another bundle is refused before anything is built; a bundle that fails to verify, or to
# move into place, leaves the last one in place, and a TERM between the swap's two moves never leaves none.
# The real /Applications is only ever named with --dry-run, so a regressed script still cannot write there.
set -euo pipefail

REAL="$(cd "$(dirname "$0")/../.." && pwd -P)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
TMP="$(cd "$TMP" && pwd -P)"
fail() { echo "bundle_app_test: $*" >&2; exit 1; }

CLIENT="$TMP/client"
for file in scripts/bundle-app.sh scripts/cargo_facts.py assets/AppIcon.icns crates/ccm-app/Cargo.toml \
  crates/ccm-app/src/main.rs crates/ccm-ui/src/lib.rs crates/ccm-ui/src/state/hooks.rs; do
  mkdir -p "$(dirname "$CLIENT/$file")"
  cp "$REAL/$file" "$CLIENT/$file"
done
# Its own test is scripts/tests/own_target_test.sh; here it only has to run for both workspaces before any build.
mkdir -p "$TMP/scripts"
printf '#!/bin/sh\necho "own $(cd "$1" && pwd -P)" >>"%s/own.log"\n[ ! -e "%s/cargo.log" ] || echo "after cargo" >>"%s/own.log"\n' "$TMP" "$TMP" "$TMP" >"$TMP/scripts/own-target.sh"
chmod +x "$TMP/scripts/own-target.sh"
git -C "$CLIENT" init -q
git -C "$CLIENT" add -A
git -C "$CLIENT" -c user.name=t -c user.email=t@example.invalid commit -qm fixture
SCRIPT="$CLIENT/scripts/bundle-app.sh"

export HOME="$TMP/home" BUNDLE_DIR="$TMP/build" CARGO_TARGET_DIR="$TMP/target"
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_BUILD_TARGET CARGO_HOME CCM_SKIP_TEARDOWN CCM_NO_COOL
for name in $(compgen -e | grep -E '^CARGO_PROFILE_|^CARGO_TARGET_.*_RUSTFLAGS$' || true); do unset "$name"; done
mkdir -p "$HOME" "$TMP/bin"
# cargo logs each call; `test` reports STUB_PASSED passed tests, `build` writes a release binary that refuses every
# headless flag but STUB_ACCEPTS, logs each run, and drops its refusal text under STUB_UNGUARDED, and reports it (among
# other artifacts) as JSON, the way --message-format=json does, unless STUB_NO_ARTIFACT.
BIN="$TMP/artifacts/ccm-app-0123abcd"
cat >"$TMP/bin/cargo" <<EOF
#!/usr/bin/env bash
echo "\$1" >>"$TMP/cargo.log"
echo "\$1 \${STUB_QOS:-normal}" >>"$TMP/qos.log"
printf '%s|%s|%s\n' "\$1" "\$(pwd -P)" "\$*" >>"$TMP/cargo-calls.log"
if [[ "\$1" == test ]]; then echo "test result: ok. \${STUB_PASSED:-4} passed; 0 failed"; exit 0; fi
[[ " \$* " == *" --message-format=json-render-diagnostics "* ]] || { echo "no --message-format=json: \$*" >&2; exit 9; }
if [[ -n "\${STUB_BUILD_BLOCK_DIR:-}" ]]; then
  printf '%s\n' "\$\$" >>"\$STUB_BUILD_BLOCK_DIR/pids"
  exec /bin/sleep 30
fi
mkdir -p "$TMP/artifacts" "$TMP/target/release"
if [[ " \$* " == *" --bin ccm "* ]]; then
  [[ -z "\${STUB_HELPER_BUILD_FAILS:-}" ]] || { echo "stub ccm build error" >&2; exit 1; }
  cp /usr/bin/true "$TMP/artifacts/ccm"
  [[ -n "\${STUB_NO_HELPER:-}" ]] || echo '{"reason":"compiler-artifact","target":{"name":"ccm","kind":["bin"]},"executable":"$TMP/artifacts/ccm"}'
  exit 0
fi
[[ -z "\${STUB_APP_BUILD_FAILS:-}" ]] || { echo "stub ccm-app build error" >&2; exit 1; }
{
  echo '#!/usr/bin/env bash'
  echo 'echo "\$*" >>"$TMP/ran.log"'
  echo 'if [[ "\$1" == --* && "\$1" != "\${STUB_ACCEPTS:-}" ]]; then'
  if [[ -n "\${STUB_UNGUARDED:-}" ]]; then echo 'echo no; exit 2'; else echo 'echo "ccm-app: refusing to open a window for a test run" >&2; exit 2'; fi
  echo 'fi'
} >"$BIN"
chmod +x "$BIN"
# A stale binary where a guessed path would look.
printf '#!/bin/sh\nexit 0\n' >"$TMP/target/release/ccm-app"
chmod +x "$TMP/target/release/ccm-app"
echo '{"reason":"compiler-artifact","target":{"name":"ccm_core","kind":["lib"]},"executable":null}'
[[ -n "\${STUB_NO_ARTIFACT:-}" ]] || echo '{"reason":"compiler-artifact","target":{"name":"ccm-app","kind":["bin"]},"executable":"$BIN"}'
echo '{"reason":"build-finished","success":true}'
EOF
# taskpolicy marks what it runs, and all that starts, with the QoS it was asked for.
printf '#!/bin/sh\n[ "$1" = -c ] || exit 9\nexport STUB_QOS="$2"\nshift 2\nexec "$@"\n' >"$TMP/bin/taskpolicy"
# mv of the staging copy into place fails under STUB_MV_FAILS, and first sends its caller a TERM under STUB_MV_TERMS.
cat >"$TMP/bin/mv" <<'EOF'
#!/usr/bin/env bash
if [[ "$1" == *".staging."* ]]; then
  [[ -z "${STUB_MV_TERMS:-}" ]] || kill -TERM "$PPID"
  [[ -z "${STUB_MV_FAILS:-}" ]] || { echo "mv: stub failure" >&2; exit 1; }
fi
exec /bin/mv "$@"
EOF
# codesign --verify fails under STUB_VERIFY_FAILS.
cat >"$TMP/bin/codesign" <<'EOF'
#!/usr/bin/env bash
if [[ "$1" == -d ]]; then echo "Identifier=$(plutil -extract CFBundleIdentifier raw -o - "${*: -1}/Contents/Info.plist")" >&2; fi
if [[ "$1" == --verify && -n "${STUB_VERIFY_FAILS:-}" ]]; then echo "invalid signature" >&2; exit 1; fi
exit 0
EOF
chmod +x "$TMP/bin/"*
export PATH="$TMP/bin:$PATH"
key() { plutil -extract "$2" raw -o - "$1/Contents/Info.plist"; }
app="$BUNDLE_DIR/Claude Code Manager.app"

"$SCRIPT" >"$TMP/out" 2>&1 || fail "the bundle fails: $(cat "$TMP/out")"
[[ "$(key "$app" CFBundleIdentifier)" == dev.zilly.claude-code-manager && "$(key "$app" CFBundleExecutable)" == ClaudeCodeManager &&
  "$(key "$app" CFBundleName)" == "Claude Code Manager" ]] || fail "the bundle's identity changed"
# plutil prints an array's length as its raw value.
[[ "$(key "$app" CFBundleURLTypes)" == 1 && "$(key "$app" CFBundleURLTypes.0.CFBundleURLSchemes)" == 2 &&
  "$(key "$app" CFBundleURLTypes.0.CFBundleURLSchemes.0)" == claude-code-manager &&
  "$(key "$app" CFBundleURLTypes.0.CFBundleURLSchemes.1)" == ccm ]] ||
  fail "the bundle must declare exactly claude-code-manager:// and ccm://, the links ccm_domain::deep_link reads"
[[ "$(key "$app" CFBundleIconFile)" == AppIcon ]] && cmp -s "$app/Contents/Resources/AppIcon.icns" "$CLIENT/assets/AppIcon.icns" ||
  fail "the bundle's icon isn't client/assets/AppIcon.icns"
[[ -n "$(key "$app" CCMCommit)" && "$(key "$app" CFBundleShortVersionString)" == "$(sed -n 's/^version = "\(.*\)"$/\1/p' "$CLIENT/crates/ccm-app/Cargo.toml")" ]] ||
  fail "the bundle carries no commit or the wrong version"
[[ "$(LC_ALL=C ls "$app/Contents/MacOS")" == $'ClaudeCodeManager\nccm' ]] || fail "the bundle holds $(ls "$app/Contents/MacOS")"
cmp -s "$app/Contents/MacOS/ccm" "$TMP/artifacts/ccm" || fail "missing packaged ccm"
cmp -s "$app/Contents/MacOS/ClaudeCodeManager" "$BIN" || fail "the executable isn't the release binary cargo reported"
[[ "$(cat "$TMP/ran.log")" == $'--snap /dev/null\n--tree /dev/null\n--script /dev/null' ]] ||
  fail "the binary wasn't asked for each headless run: $(cat "$TMP/ran.log")"
[[ "$(cat "$TMP/cargo.log")" == $'test\nbuild\nbuild' ]] || fail "the teardown tests didn't run before the build: $(cat "$TMP/cargo.log")"
[[ "$(cat "$TMP/qos.log")" == $'test utility\nbuild normal\nbuild normal' ]] ||
  fail "only the teardown tests run at utility QoS, never the release builds: $(cat "$TMP/qos.log")"
[[ "$(cat "$TMP/own.log")" == "own $CLIENT"$'\n'"own $TMP" ]] || fail "both target dirs weren't checked before cargo ran: $(cat "$TMP/own.log")"
grep -Fq "build|$CLIENT|" "$TMP/cargo-calls.log" || fail "ccm-app did not build from client/: $(cat "$TMP/cargo-calls.log")"
grep -Fq "build|$TMP|" "$TMP/cargo-calls.log" || fail "ccm did not build from the repo root: $(cat "$TMP/cargo-calls.log")"
grep -qF "open it with: open '$app'" "$TMP/out" || fail "the bundle doesn't name its launch command: $(cat "$TMP/out")"

# CCM_SKIP_TEARDOWN=1 skips the teardown tests while keeping both parallel release builds and headless refusal checks.
rm -rf "$app" "$TMP/cargo.log" "$TMP/ran.log"
CCM_SKIP_TEARDOWN=1 "$SCRIPT" >"$TMP/out" 2>&1 || fail "CCM_SKIP_TEARDOWN=1 failed: $(cat "$TMP/out")"
[[ "$(cat "$TMP/cargo.log")" == $'build\nbuild' ]] || fail "CCM_SKIP_TEARDOWN=1 ran unexpected cargo commands: $(cat "$TMP/cargo.log")"
[[ "$(cat "$TMP/ran.log")" == $'--snap /dev/null\n--tree /dev/null\n--script /dev/null' ]] ||
  fail "CCM_SKIP_TEARDOWN=1 skipped the headless refusal checks: $(cat "$TMP/ran.log")"

# CCM_SKIP_TEARDOWN=0 still runs the teardown tests.
rm -rf "$app" "$TMP/cargo.log"
CCM_SKIP_TEARDOWN=0 "$SCRIPT" >"$TMP/out" 2>&1 || fail "CCM_SKIP_TEARDOWN=0 failed: $(cat "$TMP/out")"
[[ "$(cat "$TMP/cargo.log")" == $'test\nbuild\nbuild' ]] || fail "CCM_SKIP_TEARDOWN=0 skipped teardown tests: $(cat "$TMP/cargo.log")"

# CCM_NO_COOL=1 leaves the teardown tests at normal QoS as well.
rm -rf "$app" "$TMP/qos.log"
CCM_NO_COOL=1 "$SCRIPT" >"$TMP/out" 2>&1 || fail "CCM_NO_COOL=1 failed: $(cat "$TMP/out")"
[[ "$(cat "$TMP/qos.log")" == $'test normal\nbuild normal\nbuild normal' ]] || fail "CCM_NO_COOL=1 changed a QoS: $(cat "$TMP/qos.log")"

dry="$("$SCRIPT" --dry-run)"
[[ "$(sed -n 's/^bundle_id=//p' <<<"$dry")" == dev.zilly.claude-code-manager &&
  "$(sed -n 's/^schemes=//p' <<<"$dry")" == "claude-code-manager ccm" ]] || fail "--dry-run's identity differs: $dry"

# refused EXPECT [VAR=value…]: bundle-app.sh exits 1 naming EXPECT and builds no bundle.
refused() {
  local expect="$1" code=0
  shift
  rm -rf "$app" "$TMP/cargo.log" "$TMP/ran.log"
  env "$@" "$SCRIPT" >"$TMP/out" 2>&1 || code=$?
  [[ "$code" == 1 ]] || fail "expected a refusal naming '$expect', got exit $code: $(cat "$TMP/out")"
  grep -qF -- "$expect" "$TMP/out" || fail "the refusal doesn't name '$expect': $(cat "$TMP/out")"
  [[ ! -e "$app" ]] || fail "a refused run ('$expect') left a bundle"
}
not_built() { [[ ! -e "$TMP/cargo.log" ]] || fail "$1: cargo ran ($(tr '\n' ' ' <"$TMP/cargo.log"))"; }

code=0; "$SCRIPT" --guided >/dev/null 2>&1 || code=$?
[[ "$code" == 3 ]] || fail "an unknown argument exits $code, not 3"
for override in RUSTFLAGS=-Cdebug-assertions CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true CARGO_BUILD_TARGET=x86_64-apple-darwin \
  CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS=-Cdebug-assertions; do
  refused "${override%%=*} is set" "$override"
  not_built "$override"
done
mkdir -p "$CLIENT/.cargo"
printf '[profile.release]\ndebug-assertions = true\n' >"$CLIENT/.cargo/config.toml"
refused "sets a profile or rustflags"
not_built "a cargo config's profile"
rm -rf "$CLIENT/.cargo"
mv "$CLIENT/assets/AppIcon.icns" "$TMP/AppIcon.icns"
refused "AppIcon.icns is missing"
not_built "no icon"
mv "$TMP/AppIcon.icns" "$CLIENT/assets/AppIcon.icns"

cp "$CLIENT/crates/ccm-app/src/main.rs" "$TMP/main.rs"
grep -v '^    rune::orderly_exit();$' "$TMP/main.rs" >"$CLIENT/crates/ccm-app/src/main.rs"
refused "must call rune::orderly_exit() before app.run()"
not_built "no orderly_exit"
cp "$TMP/main.rs" "$CLIENT/crates/ccm-app/src/main.rs"
cp "$CLIENT/crates/ccm-ui/src/state/hooks.rs" "$TMP/hooks.rs"
sed '/^pub fn on_quit(/,/^}/{/^    s\.shutdown();$/d;}' "$TMP/hooks.rs" >"$CLIENT/crates/ccm-ui/src/state/hooks.rs"
refused "state::on_quit must call s.shutdown()"
not_built "an on_quit without the shutdown"
cp "$TMP/hooks.rs" "$CLIENT/crates/ccm-ui/src/state/hooks.rs"

refused "teardown tests did not all run and pass" STUB_PASSED=3
[[ "$(cat "$TMP/cargo.log")" == test ]] || fail "a failed teardown still built: $(cat "$TMP/cargo.log")"
refused "did not refuse --tree" STUB_ACCEPTS=--tree
refused "carries no headless guard" STUB_UNGUARDED=1
[[ ! -e "$TMP/ran.log" ]] || fail "a binary without the guard was run: $(cat "$TMP/ran.log")"
refused "cargo reported no ccm executable" STUB_NO_HELPER=1
refused "cargo reported no ccm-app executable" STUB_NO_ARTIFACT=1
[[ ! -e "$TMP/ran.log" ]] || fail "a binary cargo did not report was run: $(cat "$TMP/ran.log")"
refused "ccm-app release build failed" STUB_APP_BUILD_FAILS=1
refused "ccm release build failed" STUB_HELPER_BUILD_FAILS=1

# An Applications folder, named, through a link or under HOME, is refused before anything is built; the real
# /Applications only under --dry-run, which writes nothing even where the refusal is missing.
ln -s /Applications "$TMP/linked-apps"
for dir in /Applications /Applications/sub "$TMP/linked-apps" /System/Applications /applications /applications/sub \
  /System/Volumes/Data/Applications /System/Volumes/Data/Applications/sub; do
  code=0
  BUNDLE_DIR="$dir" "$SCRIPT" --dry-run >"$TMP/out" 2>&1 || code=$?
  [[ "$code" == 1 ]] && grep -qF "where installed apps live" "$TMP/out" || fail "BUNDLE_DIR=$dir was not refused (exit $code): $(cat "$TMP/out")"
done
mkdir -p "$HOME/Applications"
ln -s "$HOME/Applications" "$TMP/home-apps"
for dir in "$HOME/Applications" "$HOME/Applications/new/build" "$TMP/home-apps" "$HOME/APPLICATIONS/new"; do
  refused "where installed apps live" BUNDLE_DIR="$dir"
  not_built "BUNDLE_DIR=$dir"
  [[ -z "$(ls -A "$HOME/Applications")" ]] || fail "BUNDLE_DIR=$dir wrote into $HOME/Applications: $(ls -A "$HOME/Applications")"
done

# Another bundle where the .app would go is left alone.
other="$TMP/other/Claude Code Manager.app"
mkdir -p "$other/Contents"
plutil -create xml1 "$other/Contents/Info.plist"
plutil -insert CFBundleIdentifier -string com.example.other "$other/Contents/Info.plist"
cp "$other/Contents/Info.plist" "$TMP/other.plist"
rm -f "$TMP/cargo.log"
code=0
BUNDLE_DIR="$TMP/other" "$SCRIPT" >"$TMP/out" 2>&1 || code=$?
[[ "$code" == 1 ]] && grep -qF "is another bundle (com.example.other)" "$TMP/out" || fail "another bundle was not refused (exit $code): $(cat "$TMP/out")"
not_built "another bundle in BUNDLE_DIR"
cmp -s "$other/Contents/Info.plist" "$TMP/other.plist" || fail "the other bundle was changed"

# A bundle that fails to verify replaces nothing and leaves no staging copy.
"$SCRIPT" >"$TMP/out" 2>&1 || fail "the bundle fails: $(cat "$TMP/out")"
printf 'last good build\n' >"$app/Contents/marker"
code=0
STUB_VERIFY_FAILS=1 "$SCRIPT" >"$TMP/out" 2>&1 || code=$?
[[ "$code" == 1 ]] && grep -qF "does not verify" "$TMP/out" || fail "a failed verify was not refused (exit $code): $(cat "$TMP/out")"
[[ "$(cat "$app/Contents/marker" 2>/dev/null)" == "last good build" ]] || fail "a bundle that failed to verify replaced the last one"
[[ -z "$(find "$BUNDLE_DIR" -mindepth 1 -maxdepth 1 -name '.*' -print)" ]] || fail "staging left behind: $(ls -A "$BUNDLE_DIR")"

"$SCRIPT" >"$TMP/out" 2>&1 || fail "the bundle fails once the fixture is restored: $(cat "$TMP/out")"

# The staging copy failing to move into place puts the last bundle back.
printf 'last good build\n' >"$app/Contents/marker"
code=0
STUB_MV_FAILS=1 "$SCRIPT" >"$TMP/out" 2>&1 || code=$?
[[ "$code" == 1 ]] && grep -qF "the last one is back" "$TMP/out" || fail "a failed move was not refused (exit $code): $(cat "$TMP/out")"
[[ "$(cat "$app/Contents/marker" 2>/dev/null)" == "last good build" ]] || fail "a failed move lost the last bundle"
[[ -z "$(find "$BUNDLE_DIR" -mindepth 1 -maxdepth 1 -name '.*' -print)" ]] || fail "a failed move left $(ls -A "$BUNDLE_DIR")"

# A TERM between the two moves waits for the swap: the new bundle lands and nothing is left beside it.
code=0
STUB_MV_TERMS=1 "$SCRIPT" >"$TMP/out" 2>&1 || code=$?
[[ "$code" == 0 ]] || fail "a TERM during the swap ended the run (exit $code): $(cat "$TMP/out")"
[[ -f "$app/Contents/Info.plist" && ! -e "$app/Contents/marker" ]] || fail "a TERM during the swap left no new bundle: $(ls -A "$BUNDLE_DIR")"
[[ -z "$(find "$BUNDLE_DIR" -mindepth 1 -maxdepth 1 -name '.*' -print)" ]] || fail "a TERM during the swap left $(ls -A "$BUNDLE_DIR")"
# A TERM during the parallel build kills both cargo children and removes the temporary build dir.
block_dir="$TMP/block"
build_tmpdir="$TMP/build-tmp"
mkdir -p "$block_dir" "$build_tmpdir"
TMPDIR="$build_tmpdir" CCM_SKIP_TEARDOWN=1 STUB_BUILD_BLOCK_DIR="$block_dir" "$SCRIPT" >"$TMP/out" 2>&1 &
bundler_pid=$!
for _ in $(seq 100); do
  [[ -f "$block_dir/pids" && "$(wc -l <"$block_dir/pids")" -ge 2 ]] && break
  sleep 0.05
done
[[ -f "$block_dir/pids" && "$(wc -l <"$block_dir/pids")" -eq 2 ]] || {
  kill -TERM "$bundler_pid" 2>/dev/null || true
  wait "$bundler_pid" 2>/dev/null || true
  fail "parallel cargo stubs did not both start: $(cat "$TMP/out")"
}
kill -TERM "$bundler_pid"
code=0
wait "$bundler_pid" || code=$?
[[ "$code" == 143 ]] || fail "TERM during parallel build exited $code, not 143: $(cat "$TMP/out")"
while IFS= read -r child_pid; do
  if kill -0 "$child_pid" 2>/dev/null; then
    kill -KILL "$child_pid" 2>/dev/null || true
    fail "TERM during parallel build leaked cargo child $child_pid"
  fi
done <"$block_dir/pids"
[[ -z "$(ls -A "$build_tmpdir")" ]] || fail "TERM during parallel build left temp files: $(ls -A "$build_tmpdir")"
echo "bundle_app_test: ok"
