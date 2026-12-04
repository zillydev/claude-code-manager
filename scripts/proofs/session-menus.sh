#!/usr/bin/env bash
# Proof: a session row's and a message's ⋯ menu stay on screen with the pointer off their row, a row's right-click menu offers the same actions, and the rows and menu items keep their height under a real pointer.
# fixture: scripts/fork-fixture.sh
set -euo pipefail

uid() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("6f6b5e2a-8a51-4a4e-9a7e-0f0f0f0f0f0f"), sys.argv[1]))' "$1"; }
row() { printf '[data-session-id="%s"]' "$(uid "session-$1")"; }
msg() { printf '[data-msg-uuids~="%s"]' "$(uid "$1")"; }
# Shown, through every ancestor: an `invisible` or transparent hover strip hides the menu inside it.
shown() { printf 'document.querySelector(%s)?.checkVisibility({ visibilityProperty: true, opacityProperty: true }) === true' "$1"; }

scripts/ui focus
scripts/ui wait "$(row B)" --timeout 10

# The ⋯ trigger shows on CSS :hover, which only a real click applies here, so it is clicked from the page before
# any real click lands on row B: the pointer is then off the row, the state in which the menu used to vanish.
scripts/ui js "document.querySelector('$(row B) button[title=\"Session actions\"]').click()"
scripts/ui until "$(shown "'$(row B) [role=menu]'")" --timeout 5
scripts/ui click 'text=Rename'
scripts/ui wait "$(row B) input" --timeout 5
scripts/ui key Escape

scripts/ui clipboard --clear
pasteboard_before="$(scripts/ui pasteboard)"
scripts/ui js "document.querySelector('$(row B) button[title=\"Session actions\"]').click()"
scripts/ui until "$(shown "'$(row B) [role=menu]'")" --timeout 5
scripts/ui click 'text=Copy link'
scripts/ui until "document.querySelector('$(row B)')?.innerText.includes('link copied ✓')" --timeout 5

scripts/ui click --right "$(row B)"
scripts/ui wait 'text=Copy link' --timeout 5
scripts/ui key Escape
scripts/ui wait '[role=menu]' --gone --timeout 5

scripts/ui click --right "$(row B)"
scripts/ui click 'text=Copy link'
scripts/ui wait '[role=menu]' --gone --timeout 5
scripts/ui until "document.querySelector('$(row B)')?.innerText.includes('link copied ✓')" --timeout 5
[[ "$(scripts/ui pasteboard)" == "$pasteboard_before" ]]
clip="$(scripts/ui clipboard)"
python3 -I - "$clip" "$(uid session-B)" <<'PY'
import json, sys
want = ("copy_text", f"claude-code-manager://session/{sys.argv[2]}")
entries = [(e["via"], e["text"]) for e in json.loads(sys.argv[1])]
assert entries == [want, want], entries
PY

scripts/ui click "$(row B)"
scripts/ui wait "$(msg B-u1)" --timeout 10
scripts/ui js "document.querySelector('$(msg B-u1) button[title=\"Message actions\"]').click()"
scripts/ui until "$(shown "'$(msg B-u1) [role=menu]'")" --timeout 5
scripts/ui wait 'text=Fork from here' --timeout 5
# The sidebar's rows and the open menu's items keep their height under a real pointer.
scripts/ui check hover-stable
scripts/ui until "$(shown "'$(msg B-u1) [role=menu]'")" --timeout 5
