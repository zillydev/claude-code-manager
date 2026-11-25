#!/usr/bin/env bash
# Proof: a copy on a sandbox without CM_CLAUDE_BIN starts no claude in a Claude Code session's Terminal tab, and says why there.
# fixture: scripts/fork-fixture.sh
set -euo pipefail

refusal='The agent copy starts Claude Code only with CM_CLAUDE_BIN and a sandbox, or in the real-claude lane (scripts/agent-app.sh --real-claude)'
row() { printf '[data-session-id="%s"]' "$(python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("6f6b5e2a-8a51-4a4e-9a7e-0f0f0f0f0f0f"), "session-" + sys.argv[1]))' "$1")"; }
# The terminal's rows wrap a long line anywhere, so it is compared with its whitespace gone.
squeezed() { python3 -I -c 'import json, sys; print(json.dumps("".join(sys.argv[1].split())))' "$1"; }
shown_terminal='[...document.querySelectorAll(".xterm-rows")].filter((r) => r.offsetParent).map((r) => r.innerText).join("").replace(/\s+/g, "")'

# Where scripts/prove names a stand-in, this copy runs without one.
if [[ -n "${CM_CLAUDE_BIN:-}" ]]; then
  env -u CM_CLAUDE_BIN scripts/agent-app.sh restart --sandbox "$PROOF_SANDBOX" --agy-sandbox "$PROOF_AGY_SANDBOX" --agy-home "$PROOF_AGY_HOME"
fi

scripts/ui focus
scripts/ui wait "$(row A)" --timeout 10
scripts/ui click "$(row A)"
scripts/ui key cmd+e
scripts/ui until "($shown_terminal).includes($(squeezed "[failed to start: $refusal]"))" --timeout 10
scripts/ui wait 'text=Starting claude…' --gone --timeout 5
[[ "$(scripts/ui js 'document.querySelectorAll(".xterm").length')" == 1 ]]
