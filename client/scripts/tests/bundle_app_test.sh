#!/usr/bin/env bash
# bundle-app.sh on a scratch copy of the files it reads, with cargo and codesign stubbed and a stand-in release binary:
# the bundle's identity, executable, icon and claude-code-manager:// and ccm:// schemes, and each refusal (an argument, a
# build-flag override in the environment or a cargo config, a missing icon, a quit path missing orderly_exit or the
# backend's shutdown, teardown tests that did not all pass, and a binary that lacks or skips the headless guard) stopping
# it before a bundle exists.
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
git -C "$CLIENT" init -q
git -C "$CLIENT" add -A
git -C "$CLIENT" -c user.name=t -c user.email=t@example.invalid commit -qm fixture
SCRIPT="$CLIENT/scripts/bundle-app.sh"

export HOME="$TMP/home" BUNDLE_DIR="$TMP/build" CARGO_TARGET_DIR="$TMP/target"
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_BUILD_TARGET CARGO_HOME
for name in $(compgen -e | grep -E '^CARGO_PROFILE_|^CARGO_TARGET_.*_RUSTFLAGS$' || true); do unset "$name"; done
mkdir -p "$HOME" "$TMP/bin"
# cargo logs each call; `test` reports STUB_PASSED passed tests, `build` writes a release binary that refuses every
# headless flag but STUB_ACCEPTS, logs each run, and drops its refusal text under STUB_UNGUARDED.
cat >"$TMP/bin/cargo" <<EOF
#!/usr/bin/env bash
echo "\$1" >>"$TMP/cargo.log"
if [[ "\$1" == test ]]; then echo "test result: ok. \${STUB_PASSED:-4} passed; 0 failed"; exit 0; fi
mkdir -p "$TMP/target/release"
{
  echo '#!/usr/bin/env bash'
  echo 'echo "\$*" >>"$TMP/ran.log"'
  echo 'if [[ "\$1" == --* && "\$1" != "\${STUB_ACCEPTS:-}" ]]; then'
  if [[ -n "\${STUB_UNGUARDED:-}" ]]; then echo 'echo no; exit 2'; else echo 'echo "ccm-app: refusing to open a window for a test run" >&2; exit 2'; fi
  echo 'fi'
} >"$TMP/target/release/ccm-app"
chmod +x "$TMP/target/release/ccm-app"
EOF
cat >"$TMP/bin/codesign" <<'EOF'
#!/usr/bin/env bash
if [[ "$1" == -d ]]; then echo "Identifier=$(plutil -extract CFBundleIdentifier raw -o - "${*: -1}/Contents/Info.plist")" >&2; fi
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
[[ "$(ls "$app/Contents/MacOS")" == ClaudeCodeManager ]] || fail "the bundle holds $(ls "$app/Contents/MacOS")"
cmp -s "$app/Contents/MacOS/ClaudeCodeManager" "$TMP/target/release/ccm-app" || fail "the executable isn't the release binary"
[[ "$(cat "$TMP/ran.log")" == $'--snap /dev/null\n--tree /dev/null\n--script /dev/null' ]] ||
  fail "the binary wasn't asked for each headless run: $(cat "$TMP/ran.log")"
[[ "$(cat "$TMP/cargo.log")" == $'test\nbuild' ]] || fail "the teardown tests didn't run before the build: $(cat "$TMP/cargo.log")"
grep -qF "open it with: open '$app'" "$TMP/out" || fail "the bundle doesn't name its launch command: $(cat "$TMP/out")"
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

"$SCRIPT" >"$TMP/out" 2>&1 || fail "the bundle fails once the fixture is restored: $(cat "$TMP/out")"
echo "bundle_app_test: ok"
