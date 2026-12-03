#!/usr/bin/env bash
# client/scripts/real-lane-tests.sh [TEST NAME FILTER...] (`make smoke-real-core`): ccm-core's opt-in real-lane tests
# (crates/ccm-core/tests/integration, every one #[ignore]d) against the installed claude and agy on the agents' lanes
# (scripts/real-claude.sh, scripts/real-agy.sh), never the user's own ~/.claude or ~/.gemini. It refuses (exit 2) a lane
# that is signed out, naming the one-time login only the user runs; claims both lanes for its own pid and releases them
# on any exit; and fails when a process group a test ran or a process naming a test session outlives the run. It spends
# real model turns, so it runs on demand only.
set -euo pipefail

CLIENT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
ROOT="${CLIENT%/*}"

say() { printf '\033[1;35m[real-lane]\033[0m %s\n' "$*" >&2; }

# Nothing inherited may sign a CLI in another way or point it at another store: the lanes' own login and home only.
for v in $(compgen -e); do
  if [[ "$v" == AGY_* || "$v" == GEMINI_* || "$v" == ANTIGRAVITY_* || "$v" == CLAUDE* ]]; then unset "$v"; fi
done

for cli in claude agy; do
  command -v "$cli" >/dev/null || { say "no $cli on PATH"; exit 1; }
done
if ! "$ROOT/scripts/real-claude.sh" status | grep -qx 'login=yes'; then
  say "the claude lane is not logged in; log it in once: CLAUDE_CONFIG_DIR=$("$ROOT/scripts/real-claude.sh" path) claude auth login"
  exit 2
fi
if ! "$ROOT/scripts/real-agy.sh" status | grep -qx 'login=yes'; then
  say "the agy lane is not signed in; sign it in once, in your own terminal: $ROOT/scripts/real-agy.sh login"
  exit 2
fi

cd "$CLIENT"
# Built before a lane is held, so a compile error spends nothing and blocks no one.
cargo test -q -p ccm-core --locked --test integration --no-run

RUN="$(mktemp -d "${TMPDIR:-/tmp}/ccm-real-lane.XXXXXX")"
: >"$RUN/sessions"
: >"$RUN/groups"

# Every group a test noted that still has a member, and every process naming a test session.
leaks() {
  local pgid id
  while read -r pgid; do
    if [[ -n "$pgid" ]] && kill -0 -- "-$pgid" 2>/dev/null; then echo "group $pgid: $(pgrep -g "$pgid" | tr '\n' ' ')"; fi
  done <"$RUN/groups"
  while read -r id; do
    [[ -n "$id" ]] && pgrep -lf "$id" || true
  done <"$RUN/sessions"
}

finish() {
  local rc=$? left
  left="$(leaks)"
  if [[ -n "$left" ]]; then
    say "processes outlived the tests:"
    printf '%s\n' "$left" >&2
    rc=1
  fi
  "$ROOT/scripts/real-claude.sh" release >/dev/null 2>&1 || true
  "$ROOT/scripts/real-agy.sh" release >/dev/null 2>&1 || true
  rm -rf "$RUN"
  if [[ $rc == 0 ]]; then say "PASS"; else say "FAIL (exit $rc)"; fi
  exit $rc
}
trap finish EXIT
trap 'exit 130' INT TERM

"$ROOT/scripts/real-claude.sh" claim --pid $$
"$ROOT/scripts/real-agy.sh" claim --pid $$

export CCM_REAL_CLAUDE_DIR CCM_REAL_AGY_HOME CCM_REAL_RUN="$RUN"
CCM_REAL_CLAUDE_DIR="$("$ROOT/scripts/real-claude.sh" path)"
CCM_REAL_AGY_HOME="$("$ROOT/scripts/real-agy.sh" path)"
# Asked under the lanes too, so not even a version check reads or writes the user's own ~/.claude or ~/.gemini.
say "claude $(CLAUDE_CONFIG_DIR="$CCM_REAL_CLAUDE_DIR" claude --version 2>/dev/null | head -1)"
say "agy $(HOME="$CCM_REAL_AGY_HOME" agy --version 2>/dev/null | head -1)"
cargo test -p ccm-core --locked --test integration -- --ignored --test-threads=1 --nocapture "$@"
