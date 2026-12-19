#!/usr/bin/env bash
# client/scripts/check-structure.sh: the client gates a line pattern can't express. The rune-free boundary of
# ccm-domain and ccm-core and the domain's dependency allowlist (with every optional feature on), crates/core reached
# only through ccm-core and only at ../crates/core, the root workspace reaching into client/ only from crates/orch and
# only to ccm-core and ccm-domain, both workspaces' unwrap/expect lint wiring, Rune's headless tooling staying
# compiled into dev and test builds, and the build profiles, build flags and Rune features staying exactly as reviewed.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
exec python3 -I "$CLIENT/scripts/cargo_facts.py" "$CLIENT" check
