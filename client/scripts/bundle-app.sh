#!/usr/bin/env bash
# client/scripts/bundle-app.sh [--dry-run]: builds a release ccm-app and packages it as client/build/Claude Code
# Manager.app, bundle id dev.zilly.claude-code-manager, with client/assets/AppIcon.icns and both the
# claude-code-manager:// and ccm:// schemes. It refuses build-flag overrides, checks the quit path (orderly_exit,
# on_quit's backend shutdown and, unless CCM_SKIP_TEARDOWN=1 is set, the CLIs' process-group teardown) and that the
# release binary refuses every headless run, ad-hoc signs and verifies the bundle in a staging copy before it replaces
# the last one, and never launches it: `open` it by hand. --dry-run prints the bundle's identity and builds nothing.
# BUNDLE_DIR (default client/build) is where the .app goes: never an Applications folder (install-app.sh alone writes
# those), and never over another bundle.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
APP_NAME="Claude Code Manager"
BUNDLE_ID="dev.zilly.claude-code-manager"
EXECUTABLE="ClaudeCodeManager"
SCHEMES=(claude-code-manager ccm)
ICON="$CLIENT/assets/AppIcon.icns"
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
fail() {
  echo "bundle-app: $*" >&2
  exit 1
}

# A path's canonical form, though its last parts may not exist yet.
canonical() {
  local dir="$1" rest="" base
  while [[ ! -d "$dir" ]]; do
    rest="/$(basename "$dir")$rest"
    dir="$(dirname "$dir")"
  done
  base="$(cd "$dir" && pwd -P)"
  if [[ -z "$rest" ]]; then echo "$base"; else echo "${base%/}$rest"; fi
}
# The Applications folder DIR is or lies in, compared by file identity (-ef) on DIR's existing folders: a link, the Data
# volume's firmlink (/System/Volumes/Data/Applications) or another case (/applications) names the same folder.
applications_of() {
  local dir="$1" apps
  while :; do
    for apps in /Applications /System/Applications ${HOME:+"$HOME/Applications"}; do
      if [[ -d "$dir" && -d "$apps" && "$dir" -ef "$apps" ]]; then
        echo "$apps"
        return 0
      fi
    done
    [[ "$dir" != / ]] || return 1
    dir="$(dirname "$dir")"
  done
}
out_dir="$(canonical "${BUNDLE_DIR:-$CLIENT/build}")"
if apps="$(applications_of "$out_dir")"; then
  fail "BUNDLE_DIR ($out_dir) is in $apps, where installed apps live; build into client/build and install with make install"
fi
app="$out_dir/$APP_NAME.app"
if [[ -e "$app" ]]; then
  found="$(plutil -extract CFBundleIdentifier raw -o - "$app/Contents/Info.plist" 2>/dev/null || true)"
  [[ "$found" == "$BUNDLE_ID" ]] || fail "$app is another bundle (${found:-no bundle id}), not $BUNDLE_ID; move it or pick another BUNDLE_DIR"
fi

if [[ -n "$dry_run" ]]; then
  printf 'app=%s\nbundle_id=%s\nexecutable=%s\nschemes=%s\n' "$app" "$BUNDLE_ID" "$EXECUTABLE" "${SCHEMES[*]}"
  exit 0
fi

[[ "$(uname -s)" == "Darwin" ]] || fail "a macOS .app is built on macOS"
[[ -s "$ICON" ]] || fail "$ICON is missing; the bundle's icon is that file"
for name in RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_BUILD_TARGET \
  $(compgen -e | grep -E '^CARGO_PROFILE_|^CARGO_TARGET_.*_RUSTFLAGS$' || true); do
  [[ -z "${!name+set}" ]] || fail "$name is set; the bundle is the plain release profile, so unset it and run again"
done
configs="$(python3 -I "$CLIENT/scripts/cargo_facts.py" "$CLIENT" configs)" || fail "reading the cargo configs failed"
[[ -z "$configs" ]] || fail "a cargo config sets a profile or rustflags; the bundle is the plain release profile: $configs"

# Rune ends the process without Drop by default (rune quit.rs:120-131): main asks for an orderly exit before the app
# runs, and the final on_quit flush releases the connection once every window has stored its drafts.
main="$CLIENT/crates/ccm-app/src/main.rs"
orderly="$(grep -n '^    rune::orderly_exit();$' "$main" | head -1 | cut -d: -f1 || true)"
runs="$(grep -n '^    app.run();$' "$main" | head -1 | cut -d: -f1 || true)"
[[ -n "$orderly" && -n "$runs" && "$orderly" -lt "$runs" ]] ||
  fail "main.rs must call rune::orderly_exit() before app.run(), or a quit skips the backend's shutdown"
grep -q '\.on_quit(state::on_quit)' "$CLIENT/crates/ccm-ui/src/lib.rs" ||
  fail "ccm_ui::app must install .on_quit(state::on_quit), the hook that stops the backend"
grep -q '^    s\.shutdown();$' <<<"$(sed -n '/^pub fn on_quit(/,/^}/p' "$CLIENT/crates/ccm-ui/src/state/hooks.rs")" ||
  fail "state::on_quit must call s.shutdown(), after the last window flush"

"$CLIENT/../scripts/own-target.sh" "$CLIENT"
"$CLIENT/../scripts/own-target.sh" "$CLIENT/.."
cd "$CLIENT"
if [[ "${CCM_SKIP_TEARDOWN:-}" != 1 ]]; then
  # This command alone, not scripts/cool.sh, which would hold the release builds below at utility QoS too.
  cool=()
  if [[ -z "${CCM_NO_COOL:-}" ]] && command -v taskpolicy >/dev/null 2>&1; then cool=(taskpolicy -c utility); fi
  set +e
  teardown="$(${cool[@]+"${cool[@]}"} cargo test -p ccm-core -p ccm-ui --test offline --locked -- --exact "${TEARDOWN_TESTS[@]}" 2>&1)"
  status=$?
  set -e
  [[ "$status" -eq 0 && "$teardown" == *"test result: ok. ${#TEARDOWN_TESTS[@]} passed"* ]] ||
    fail "the process-group teardown tests did not all run and pass (exit $status; rename them here if they moved):
$(tail -20 <<<"$teardown")"
fi

build_tmp="$(mktemp -d)"
app_pid=""
helper_pid=""
cleanup_build() {
  local pid
  for pid in "$app_pid" "$helper_pid"; do
    if [[ -n "$pid" ]]; then
      kill "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
    fi
  done
  rm -rf "$build_tmp"
}
trap cleanup_build EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

# Build each workspace from its own root so rustup picks its toolchain and both release builds run in parallel.
(cd "$CLIENT" && exec cargo build --manifest-path "$CLIENT/Cargo.toml" -p ccm-app --bin ccm-app --release --locked --message-format=json-render-diagnostics) >"$build_tmp/ccm-app.json" 2>"$build_tmp/ccm-app.err" &
app_pid=$!
(cd "$CLIENT/.." && exec cargo build --manifest-path "$CLIENT/../Cargo.toml" -p claude-code-manager-cli --bin ccm --release --locked --message-format=json-render-diagnostics) >"$build_tmp/ccm.json" 2>"$build_tmp/ccm.err" &
helper_pid=$!

app_rc=0
helper_rc=0
wait "$app_pid" || app_rc=$?
app_pid=""
wait "$helper_pid" || helper_rc=$?
helper_pid=""
cat "$build_tmp/ccm-app.err" >&2
cat "$build_tmp/ccm.err" >&2
[[ "$app_rc" -eq 0 ]] || fail "the ccm-app release build failed (exit $app_rc, above)"
[[ "$helper_rc" -eq 0 ]] || fail "the ccm release build failed (exit $helper_rc, above)"

# The executable cargo itself reports building, wherever a target dir or config puts it.
extract_executable() {
  local binary="$1" json_file="$2" path
  path="$(python3 -I -c 'import json, sys
for line in sys.stdin:
    m = json.loads(line) if line.startswith("{") else {}
    if m.get("reason") == "compiler-artifact" and m["target"]["name"] == sys.argv[1] and "bin" in m["target"]["kind"]:
        print(m.get("executable") or "")
' "$binary" <"$json_file" | tail -1)"
  [[ -n "$path" && -f "$path" && -x "$path" ]] || fail "cargo reported no $binary executable (got '${path:-nothing}')"
  printf '%s\n' "$path"
}
bin="$(extract_executable ccm-app "$build_tmp/ccm-app.json")"
helper="$(extract_executable ccm "$build_tmp/ccm.json")"
rm -rf "$build_tmp"
trap - EXIT HUP INT TERM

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

# Built and verified beside the last bundle, which it replaces only once it verifies; whatever ends the run between the
# two moves, the last bundle goes back in place rather than with the staging copies.
mkdir -p "$out_dir"
stage="$out_dir/.$APP_NAME.app.staging.$$"
previous="$out_dir/.$APP_NAME.app.previous.$$"
cleanup() {
  if [[ ! -e "$app" && -e "$previous" ]]; then mv "$previous" "$app"; fi
  rm -rf "$stage" "$previous"
}
trap cleanup EXIT
mkdir -p "$stage/Contents/MacOS" "$stage/Contents/Resources"
cp "$bin" "$stage/Contents/MacOS/$EXECUTABLE"
cp "$helper" "$stage/Contents/MacOS/ccm"
codesign --force --sign - "$stage/Contents/MacOS/ccm" || fail "signing the ccm helper failed"
codesign --verify --strict "$stage/Contents/MacOS/ccm" || fail "the ccm helper does not verify"
cp "$ICON" "$stage/Contents/Resources/AppIcon.icns"
schemes="$(printf '<string>%s</string>' "${SCHEMES[@]}")"
cat >"$stage/Contents/Info.plist" <<PLIST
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
            <key>CFBundleURLSchemes</key><array>$schemes</array>
        </dict>
    </array>
    <key>LSMinimumSystemVersion</key><string>14.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSPrincipalClass</key><string>NSApplication</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
</dict>
</plist>
PLIST
plutil -lint -s "$stage/Contents/Info.plist" || fail "Info.plist does not parse"

codesign --force --sign - "$stage" || fail "signing the bundle failed"
codesign --verify --strict --verbose=2 "$stage" || fail "the signed bundle does not verify"
signed="$(codesign -d --verbose=2 "$stage" 2>&1 | sed -n 's/^Identifier=//p')"
[[ "$signed" == "$BUNDLE_ID" ]] || fail "signed as '$signed', not $BUNDLE_ID"

# A ^C or TERM between the two moves would leave no bundle at $app, so both run with INT and TERM ignored.
trap '' INT TERM
if [[ -e "$app" ]]; then mv "$app" "$previous"; fi
mv "$stage" "$app" || fail "could not move the new bundle into place; the last one is back"
trap - INT TERM
rm -rf "$previous"

echo "bundle-app: built $app ($version, build $build, $commit), signed ad hoc as $BUNDLE_ID"
echo "bundle-app: open it with: open '$app'"
