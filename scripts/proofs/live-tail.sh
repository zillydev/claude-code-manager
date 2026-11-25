#!/usr/bin/env bash
# Proof: an open session streams in its new lines, and one opened while another is still being written shows none of the other's.
# fixture: scripts/status-fixture.sh
set -euo pipefail
source scripts/proofs/lib/expect.sh

fx() { scripts/status-fixture.sh "$PROOF_SANDBOX" "$@" >/dev/null; }
row() { printf '[data-session-id="%s"]' "$(scripts/status-fixture.sh "$PROOF_SANDBOX" id "$1")"; }
pane="document.querySelector('[data-seg-id]')?.closest('.relative.flex-col')?.innerText ?? ''"
prompts() { printf "[...document.querySelectorAll('[data-seg-id\$=\":user-text\"]')].map(e => e.textContent).filter(t => t.includes('%s')).length" "$1"; }

scripts/ui focus
scripts/ui click "$(row working)"
scripts/ui until "$(prompts 'working: run the build') === 1" --timeout 10
fx working prompt
scripts/ui until "$(prompts 'working: run the build') === 2" --timeout 5

# Claude keeps writing the first session while the second one opens: a batch the first's tail had already
# picked up must not land in the second's transcript.
writer() { while :; do fx working prompt; done; }
writer &
pid=$!
trap 'kill $pid 2>/dev/null || true' EXIT
for _ in 1 2 3; do
  scripts/ui click "$(row working)"
  scripts/ui until "$(prompts 'working: run the build') >= 4" --timeout 5
  scripts/ui click "$(row reply)"
  scripts/ui until "$(prompts 'reply: run the build') === 1" --timeout 10
  expect_exit 1 scripts/ui until "($pane).includes('working:')" --timeout 2
done
kill "$pid"
wait "$pid" 2>/dev/null || true

# The session now open still streams its own.
fx reply prompt
scripts/ui until "$(prompts 'reply: run the build') === 2" --timeout 5
[[ "$(scripts/ui js "($pane).includes('working:')")" == false ]]
