#!/usr/bin/env bash
# own-target.sh on two throwaway checkouts: a target dir cloned from the one whose tests pass hides the other's failing
# tests, in the workspace and in a crate of another below it, until it is cleaned; a checkout's own target dir stays.
set -euo pipefail

SCRIPT="$(cd "$(dirname "$0")/../.." && pwd -P)/scripts/own-target.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
fail() { echo "own_target_test: $*" >&2; exit 1; }
# Plain local rustc: sccache would leave its own server behind, and a caller's target dir would be shared by both.
unset CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR
export RUSTC_WRAPPER="" CARGO_BUILD_RUSTC_WRAPPER="" CARGO_NET_OFFLINE=true CARGO_TERM_COLOR=never

# checkout NAME HOLDS: a workspace `app` whose test passes when HOLDS, and when `beside`, a crate of another workspace below
# its root (as client/'s are below this repo's), says so.
checkout() {
  mkdir -p "$TMP/$1/app/probe/src" "$TMP/$1/app/other/beside/src"
  printf '[workspace]\nresolver = "3"\nmembers = ["probe"]\nexclude = ["other"]\n' >"$TMP/$1/app/Cargo.toml"
  printf '[package]\nname = "probe"\nversion = "0.0.1"\nedition = "2024"\n[dependencies]\nbeside = { path = "../other/beside" }\n' >"$TMP/$1/app/probe/Cargo.toml"
  printf 'fn main() {}\n#[test]\nfn own() { assert!(%s); }\n#[test]\nfn beside() { assert!(beside::holds()); }\n' "$2" >"$TMP/$1/app/probe/src/main.rs"
  printf '[workspace]\nresolver = "3"\nmembers = ["beside"]\n' >"$TMP/$1/app/other/Cargo.toml"
  printf '[package]\nname = "beside"\nversion = "0.0.1"\nedition = "2024"\n' >"$TMP/$1/app/other/beside/Cargo.toml"
  printf 'pub fn holds() -> bool { %s }\n' "$2" >"$TMP/$1/app/other/beside/src/lib.rs"
  (cd "$TMP/$1/app" && cargo generate-lockfile --quiet)
  # Older than any build, as a worktree made before the clone is.
  find "$TMP/$1" -type f -exec touch -t 202001010000 {} +
}
tests_pass() { (cd "$TMP/$1/app" && cargo test --locked "${@:2}" >"$TMP/$1.log" 2>&1); }

checkout good true
checkout bad false
"$SCRIPT" "$TMP/good/app" || fail "a checkout without a target dir fails"
{ tests_pass good && tests_pass good --release; } || fail "the passing checkout fails: $(cat "$TMP/good.log")"
"$SCRIPT" "$TMP/good/app" 2>"$TMP/err"
[[ ! -s "$TMP/err" ]] || fail "a checkout's own target dir was cleaned: $(cat "$TMP/err")"
tests_pass good
! grep -q Compiling "$TMP/good.log" || fail "a checkout's own target dir compiles again: $(cat "$TMP/good.log")"

for profile in "" --release; do
  rm -rf "$TMP/bad/app/target"
  cp -Rp "$TMP/good/app/target" "$TMP/bad/app/target"
  # shellcheck disable=SC2086 # no argument at all for the dev profile
  tests_pass bad $profile || fail "a cloned target dir does not hide the failing tests, so this test proves nothing"
  "$SCRIPT" "$TMP/bad/app" 2>"$TMP/err"
  grep -q "was built for $(cd "$TMP/good/app" && pwd -P); cleaning" "$TMP/err" || fail "the clone's origin isn't named: $(cat "$TMP/err")"
  # shellcheck disable=SC2086
  ! tests_pass bad $profile || fail "the failing tests pass on the cloned target dir (${profile:-dev})"
  grep -q "0 passed; 2 failed" "$TMP/bad.log" || fail "a crate was not compiled (${profile:-dev}): $(cat "$TMP/bad.log")"
done

rm "$TMP/bad/app/target/.checkout"
"$SCRIPT" "$TMP/bad/app" 2>"$TMP/err"
grep -q "an unknown checkout; cleaning" "$TMP/err" || fail "a target dir without a name is trusted: $(cat "$TMP/err")"

CARGO_BUILD_TARGET_DIR="$TMP/elsewhere" "$SCRIPT" "$TMP/good/app"
[[ -f "$TMP/elsewhere/.checkout" ]] || fail "a target dir cargo is told to use elsewhere isn't the one checked"

# A repo's two workspaces on one target dir do not clean each other's builds away.
git init -q "$TMP/good"
mkdir -p "$TMP/good/more/src"
printf '[package]\nname = "more"\nversion = "0.0.1"\nedition = "2024"\n[workspace]\n' >"$TMP/good/more/Cargo.toml"
echo 'fn main() {}' >"$TMP/good/more/src/main.rs"
(cd "$TMP/good/more" && cargo generate-lockfile --quiet)
export CARGO_TARGET_DIR="$TMP/shared"
for round in first second; do
  : >"$TMP/err"
  for workspace in app more; do "$SCRIPT" "$TMP/good/$workspace" 2>>"$TMP/err"; done
done
[[ ! -s "$TMP/err" ]] || fail "two workspaces on one target dir clean it in the $round round: $(cat "$TMP/err")"
unset CARGO_TARGET_DIR

code=0; "$SCRIPT" "$TMP" 2>/dev/null || code=$?
[[ "$code" == 2 ]] || fail "a folder that is no workspace exits $code, not 2"
echo "own_target_test: ok"
