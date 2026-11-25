#!/usr/bin/env bash
# Proof: the + split button opens the new-session popover, and its ▾ menu shows on top even with the popover open, switching the CLI it starts.
set -euo pipefail

popover='input[placeholder^="paste a directory path"]'
menu='[role="menu"]'
# The menu is what the user sees at its centre, not something drawn over it.
menu_on_top='(() => { const m = document.querySelector("[role=menu]"); if (!m) return false; const r = m.getBoundingClientRect(); return m.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)); })()'

scripts/ui focus
scripts/ui click '[title="New Claude Code session"]'
scripts/ui wait "$popover" --timeout 5

scripts/ui click '[title="Start a session with…"]'
scripts/ui wait "$menu" --timeout 5
scripts/ui until "$menu_on_top" --timeout 5
scripts/ui wait "$popover" --gone --timeout 5

scripts/ui click 'text=New Agy session…'
scripts/ui wait "$menu" --gone --timeout 5
scripts/ui wait "$popover" --timeout 5
scripts/ui wait '[title="New Antigravity CLI session"]' --timeout 5
