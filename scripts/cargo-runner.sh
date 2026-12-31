#!/usr/bin/env bash
# scripts/cargo-runner.sh BIN ARGS...: cargo's runner (.cargo/config.toml), so a bare `cargo test` of the shared crates is
# held to what `make test` is: utility QoS, one of this Mac's work slots, and 4 test threads unless told otherwise.
set -u
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"

# client/ inherits this config but bounds its suites itself, as the live tests (--ignored) and the timed ones do; and
# only a test binary's name ends in cargo's hash, which leaves `cargo run` its terminal.
bounded=""
case "${CARGO_MANIFEST_DIR:-}" in "$(dirname "$DIR")"/crates/*) bounded=1 ;; esac
[[ "${1:-}" =~ -[0-9a-f]{16}$ ]] || bounded=""
case " $* " in *" --ignored "* | *" --include-ignored "*) bounded="" ;; esac
[ -n "$bounded" ] && [ -z "${CCM_HEAVY_LOCK_HELD:-}" ] || exec "$@"

# shellcheck source=cool.sh
source "$DIR/cool.sh"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-4}"
name="${1##*/}"
exec "$DIR/work-slot.sh" --label "cargo test (${name%-*})" "$@"
