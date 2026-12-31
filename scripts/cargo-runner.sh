#!/usr/bin/env bash
# scripts/cargo-runner.sh BIN ARGS...: cargo's runner (.cargo/config.toml), holding bare `cargo test` in both workspaces
# to utility QoS, one of this Mac's work slots, and 6 test threads unless told otherwise.
set -u
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"

# Live/perf (--ignored), non-test binaries (`cargo run`), heavy-test lock, and explicit slot bypass go straight through.
bounded=""
repo="$(dirname "$DIR")"
case "${CARGO_MANIFEST_DIR:-}" in "$repo"/crates/* | "$repo"/client/crates/*) bounded=1 ;; esac
[[ "${1:-}" =~ -[0-9a-f]{16}$ ]] || bounded=""
case " $* " in *" --ignored "* | *" --include-ignored "*) bounded="" ;; esac
[ -n "$bounded" ] && [ -z "${CCM_HEAVY_LOCK_HELD:-}${CCM_NO_WORK_SLOT:-}" ] || exec "$@"

# shellcheck source=cool.sh
source "$DIR/cool.sh"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-6}"
name="${1##*/}"
exec "$DIR/work-slot.sh" --label "cargo test (${name%-*})" "$@"
