#!/usr/bin/env bash
# client/scripts/bundle-app.sh [--dry-run]: builds a release ccm-app and packages it as client/build/Claude Code Manager
# Rune.app, bundle id com.zillydev.claude-code-manager.rune, beside the installed Tauri app (dev.zilly.claude-code-manager):
# its own LaunchServices identity, Rune data folder and status file (session-status.rune.json) over the same ~/.claude
# and ~/.gemini/antigravity-cli sessions. It declares only the ccm:// scheme, so claude-code-manager:// links keep reaching
# the Tauri app until the cutover. It refuses build-flag overrides, checks the quit path (orderly_exit, on_quit's backend
# shutdown and the CLIs' process-group teardown) and that the release binary refuses every headless run, ad-hoc signs
# and verifies the bundle, and never launches it: `open` it by hand. --dry-run prints the bundle's identity and builds
# nothing. BUNDLE_DIR (default client/build) is where the .app goes.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
APP_NAME="Claude Code Manager Rune"
BUNDLE_ID="com.zillydev.claude-code-manager.rune"
EXECUTABLE="ClaudeCodeManagerRune"
SCHEME="ccm"
# ccm-core's offline tests that end real process groups: a CLI's whole group on terminate and when the app dies without
# teardown, and RealBackend's and Hosts' quit ending every CLI.
TEARDOWN_TESTS=(
  process::terminate_ends_the_cli_and_everything_in_its_group
  process::the_group_dies_with_the_app_even_without_teardown
  backend::chat::the_quit_ends_every_cli_and_hands_back_what_none_read
  hosts::lifecycle::the_quit_closes_every_host_and_ends_every_driver
)
dry_run=""
for arg in "$@"; do
  case "$arg" in
    --dry-run) dry_run=1 ;;
    *) echo "usage: $0 [--dry-run]" >&2; exit 3 ;;
  esac
done
app="${BUNDLE_DIR:-$CLIENT/build}/$APP_NAME.app"

fail() {
  echo "bundle-app: $*" >&2
  exit 1
}

if [[ -n "$dry_run" ]]; then
  printf 'app=%s\nbundle_id=%s\nexecutable=%s\nscheme=%s\n' "$app" "$BUNDLE_ID" "$EXECUTABLE" "$SCHEME"
  exit 0
fi

[[ "$(uname -s)" == "Darwin" ]] || fail "a macOS .app is built on macOS"
for name in RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_BUILD_TARGET \
  $(compgen -e | grep -E '^CARGO_PROFILE_|^CARGO_TARGET_.*_RUSTFLAGS$' || true); do
  [[ -z "${!name+set}" ]] || fail "$name is set; the bundle is the plain release profile, so unset it and run again"
done
configs="$(python3 -I "$CLIENT/scripts/cargo_facts.py" "$CLIENT" configs)" || fail "reading the cargo configs failed"
[[ -z "$configs" ]] || fail "a cargo config sets a profile or rustflags; the bundle is the plain release profile: $configs"

# Rune ends the process without Drop by default (rune quit.rs:120-131): main asks for an orderly exit before the app
# runs, and every window's on_quit stops the backend, which ends each CLI's process group and removes the status file.
main="$CLIENT/crates/ccm-app/src/main.rs"
orderly="$(grep -n '^    rune::orderly_exit();$' "$main" | head -1 | cut -d: -f1 || true)"
runs="$(grep -n '^    app.run();$' "$main" | head -1 | cut -d: -f1 || true)"
[[ -n "$orderly" && -n "$runs" && "$orderly" -lt "$runs" ]] ||
  fail "main.rs must call rune::orderly_exit() before app.run(), or a quit skips the backend's shutdown"
grep -q '\.on_quit(state::on_quit)' "$CLIENT/crates/ccm-ui/src/lib.rs" ||
  fail "ccm_ui::app must install .on_quit(state::on_quit), the hook that stops the backend"
grep -q '^    s\.shutdown();$' <<<"$(sed -n '/^pub fn on_quit(/,/^}/p' "$CLIENT/crates/ccm-ui/src/state/hooks.rs")" ||
  fail "state::on_quit must call s.shutdown(), which ends every CLI's process group"

cd "$CLIENT"
set +e
teardown="$(cargo test -p ccm-core --test offline --locked -- --exact "${TEARDOWN_TESTS[@]}" 2>&1)"
status=$?
set -e
[[ "$status" -eq 0 && "$teardown" == *"test result: ok. ${#TEARDOWN_TESTS[@]} passed"* ]] ||
  fail "the process-group teardown tests did not all run and pass (exit $status; rename them here if they moved):
$(tail -20 <<<"$teardown")"

cargo build -p ccm-app --release --locked
target="${CARGO_TARGET_DIR:-$CLIENT/target}"
bin="$target/release/ccm-app"

# A release Rune compiles its headless tooling out, so the binary must refuse a test run at main's first line, before
# it touches AppKit. It is run only once it is seen to carry the refusal, and under a deadline.
refusal="refusing to open a window for a test run"
grep -aqF "$refusal" "$bin" || fail "$bin carries no headless guard; running it with --snap would open a window"
for flag in --snap --tree --script; do
  set +e
  out="$(perl -e 'alarm 20; exec @ARGV' "$bin" "$flag" /dev/null 2>&1)"
  status=$?
  set -e
  [[ "$status" -eq 2 && "$out" == *"$refusal"* ]] || fail "the release binary did not refuse $flag (exit $status): $out"
done

version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$CLIENT/crates/ccm-app/Cargo.toml" | head -1)"
build="$(git -C "$CLIENT" rev-list --count HEAD)"
commit="$(git -C "$CLIENT" rev-parse --short HEAD)"
[[ -z "$(git -C "$CLIENT" status --porcelain -- .)" ]] || commit="$commit-dirty"

work="$(mktemp -d "${TMPDIR:-/tmp}/bundle-app.XXXXXX")"
trap 'rm -rf "$work"' EXIT
icon_tool="$target/tools/app-icon"
if [[ ! -x "$icon_tool" || "$CLIENT/scripts/app-icon.swift" -nt "$icon_tool" ]]; then
  mkdir -p "$(dirname "$icon_tool")"
  swiftc -O "$CLIENT/scripts/app-icon.swift" -o "$icon_tool"
fi
"$icon_tool" "$work/AppIcon.iconset"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/$EXECUTABLE"
iconutil -c icns -o "$app/Contents/Resources/AppIcon.icns" "$work/AppIcon.iconset"
cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>$APP_NAME</string>
    <key>CFBundleDisplayName</key><string>$APP_NAME</string>
    <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
    <key>CFBundleExecutable</key><string>$EXECUTABLE</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$build</string>
    <key>CCMCommit</key><string>$commit</string>
    <key>CFBundleURLTypes</key>
    <array>
        <dict>
            <key>CFBundleURLName</key><string>$BUNDLE_ID</string>
            <key>CFBundleURLSchemes</key><array><string>$SCHEME</string></array>
        </dict>
    </array>
    <key>LSMinimumSystemVersion</key><string>14.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSPrincipalClass</key><string>NSApplication</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
</dict>
</plist>
PLIST
plutil -lint -s "$app/Contents/Info.plist" || fail "Info.plist does not parse"

codesign --force --sign - "$app"
codesign --verify --strict --verbose=2 "$app"
signed="$(codesign -d --verbose=2 "$app" 2>&1 | sed -n 's/^Identifier=//p')"
[[ "$signed" == "$BUNDLE_ID" ]] || fail "signed as '$signed', not $BUNDLE_ID"

echo "bundle-app: built $app ($version, build $build, $commit), signed ad hoc as $BUNDLE_ID"
echo "bundle-app: open it with: open '$app'"
