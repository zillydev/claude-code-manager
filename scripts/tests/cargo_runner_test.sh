#!/usr/bin/env bash
# A bare `cargo test` of a shared crate runs each test binary through cargo-runner.sh at utility QoS, in a work slot and on
# 4 threads; `cargo run`, --ignored tests, client/ and a run under the heavy-test lock go straight through. Real cargo
# and the real .cargo/config.toml on a scratch workspace, with stubs for work-slot.sh and taskpolicy that log and exec.
set -euo pipefail

REPO="$(cd "$(dirname "$0")/../.." && pwd -P)"
TMP="$(cd "$(mktemp -d)" && pwd -P)"
trap 'rm -rf "$TMP"' EXIT
fail() { echo "cargo_runner_test: $*" >&2; exit 1; }

unset CCM_COOLED CCM_NO_COOL CCM_HEAVY_LOCK_HELD CCM_WORK_SLOT_HELD RUST_TEST_THREADS CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR
export LOG="$TMP/log"
mkdir -p "$TMP/bin" "$TMP/scripts" "$TMP/.cargo"
cp "$REPO/.cargo/config.toml" "$TMP/.cargo/"
cp "$REPO/scripts/cargo-runner.sh" "$REPO/scripts/cool.sh" "$TMP/scripts/"
printf '#!/bin/sh\necho "slot $2" >>"$LOG"\nshift 2\nexec "$@"\n' >"$TMP/scripts/work-slot.sh"
printf '#!/bin/sh\necho "taskpolicy $1 $2" >>"$LOG"\nshift 2\nexec "$@"\n' >"$TMP/bin/taskpolicy"
chmod +x "$TMP/scripts/work-slot.sh" "$TMP/bin/taskpolicy"

# crate DIR: a package `probe` whose tests log their thread count and whose binary logs its arguments.
crate() {
	mkdir -p "$1/src"
	printf '[package]\nname = "probe"\nversion = "0.0.0"\nedition = "2021"\n[workspace]\n' >"$1/Cargo.toml"
	cat >"$1/src/main.rs" <<'RS'
use std::io::Write;
fn log(line: String) {
    let path = std::env::var("LOG").unwrap();
    writeln!(std::fs::OpenOptions::new().append(true).create(true).open(path).unwrap(), "{line}").unwrap();
}
fn main() {
    log(format!("run {:?}", std::env::args().skip(1).collect::<Vec<_>>()));
}
#[test]
fn quick() {
    log(format!("test threads={}", std::env::var("RUST_TEST_THREADS").unwrap_or_default()));
}
#[test]
#[ignore]
fn live() {
    log("live".into());
}
RS
}
crate "$TMP/crates/probe"
crate "$TMP/client/probe"

# logs WANT DIR CARGO-ARGS...: what running cargo in DIR logs, one line per step.
logs() {
	local want="$1" dir="$2" out
	shift 2
	rm -f "$LOG"
	out="$(cd "$TMP/$dir" && PATH="$TMP/bin:$PATH" cargo "$@" 2>&1)" || fail "cargo $* in $dir: $out"
	[ "$(cat "$LOG")" = "$want" ] || fail "cargo $* in $dir logged: $(cat "$LOG"); want: $want; set runner in .cargo/config.toml to scripts/cargo-runner.sh"
}
cooled=$'taskpolicy -c utility\nslot cargo test (probe)\n'
logs "${cooled}test threads=4" crates/probe test -q
RUST_TEST_THREADS=2 logs "${cooled}test threads=2" crates/probe test -q
logs live crates/probe test -q -- --ignored
logs 'run ["a b"]' crates/probe run -q -- "a b"
CCM_HEAVY_LOCK_HELD=1 logs "test threads=" crates/probe test -q
logs "test threads=" client/probe test -q
status=0
(cd "$TMP/crates/probe" && PATH="$TMP/bin:$PATH" LOG=/no/such/dir/log cargo test -q >/dev/null 2>&1) || status=$?
[ "$status" = 101 ] || fail "a failing test left cargo test with status $status, not 101"
echo "cargo_runner_test: ok"
