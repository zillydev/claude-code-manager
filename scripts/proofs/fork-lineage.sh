#!/usr/bin/env bash
# Proof: a fork of a fork names its direct parent in the sidebar and in its transcript, whose button opens that parent.
# fixture: scripts/fork-fixture.sh
set -euo pipefail

# Session and message ids as scripts/fork-fixture.sh derives them.
uid() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("6f6b5e2a-8a51-4a4e-9a7e-0f0f0f0f0f0f"), sys.argv[1]))' "$1"; }
row() { printf '[data-session-id="%s"]' "$(uid "session-$1")"; }
msg() { printf '[data-msg-uuids~="%s"]' "$(uid "$1")"; }
row_text() { scripts/ui eval "document.querySelector('$(row "$1")').innerText"; }

scripts/ui focus
scripts/ui wait "$(row C)" --timeout 10

# C was forked from B, itself a fork of A: C's badge names B, and A counts B but not C.
[[ "$(row_text C)" == *"⮌ from B: and how would you fix it?"* ]]
[[ "$(row_text B)" == *"⑂ 1"* ]]
[[ "$(row_text A)" == *"⑂ 3"* ]]

# Inside C, the boundary names B by its first prompt, and its button opens B at the fork point.
scripts/ui click "$(row C)"
parent='button[title="Open B: why does the parser hang on empty input? at the fork point"]'
scripts/ui wait "$parent" --timeout 10
scripts/ui click "$parent"
scripts/ui wait "$(msg B-u1)" --timeout 10
