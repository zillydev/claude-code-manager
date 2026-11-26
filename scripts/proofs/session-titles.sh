#!/usr/bin/env bash
# Proof: a session is listed under its generated title with its latest prompt beneath, for Claude Code and Agy, live while it runs; an app rename sets an alias over it without touching the file, and its header fits a narrow window.

# fixture: scripts/status-fixture.sh
# agy-fixture: scripts/agy-fixture.sh
set -euo pipefail

fx() { scripts/status-fixture.sh "$PROOF_SANDBOX" "$@" >/dev/null; }
claude_row() { printf '[data-session-id="%s"]' "$(scripts/status-fixture.sh "$PROOF_SANDBOX" id "$1")"; }
agy_row() { printf '[data-session-id="%s"]' "$(python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("a6f1c0de-7b1d-4c5e-9d2a-0a0a0a0a0a0a"), "session-" + sys.argv[1]))' "$1")"; }
lines() { printf "(document.querySelector('%s')?.innerText ?? '').split('\\\\n')" "$1"; }
pane="document.querySelector('[data-seg-id]')?.closest('.relative.flex-col')?.innerText ?? ''"

scripts/ui focus
row=$(claude_row working)
scripts/ui wait "$row" --timeout 10
# Before Claude Code titles it, the prompt is the name, shown once.
scripts/ui until "$(lines "$row").includes('working: run the build') && !$(lines "$row").some(l => l.startsWith('›'))" --timeout 5

scripts/ui click "$row"
scripts/ui until "($pane).includes('working: run the build')" --timeout 10
fx working title
scripts/ui until "$(lines "$row").includes('Build check (working)') && $(lines "$row").includes('› working: run the build')" --timeout 8
scripts/ui until "($pane).includes('Build check (working)') && ($pane).includes('› working: run the build')" --timeout 5
fx working followup
scripts/ui until "$(lines "$row").includes('› working: now ship it')" --timeout 8
scripts/ui until "($pane).includes('Build check (working)') && ($pane).includes('› working: now ship it')" --timeout 5

scripts/ui click 'input[placeholder^="Filter"]'
scripts/ui type 'now ship'
scripts/ui until "document.querySelectorAll('[data-session-id]').length === 1 && !!document.querySelector('$row')" --timeout 5
scripts/ui key cmd+a
scripts/ui key Backspace

# Renaming in the app puts an alias over the generated title, keeps the prompt beneath, and leaves the file alone.
file=$(find "$PROOF_SANDBOX/projects" -name "$(scripts/status-fixture.sh "$PROOF_SANDBOX" id working).jsonl")
size=$(wc -c < "$file")
rename_to() {
  scripts/ui click --right "$row"
  scripts/ui click 'text=Rename'
  scripts/ui wait "$row input" --timeout 5
  scripts/ui key cmd+a
  scripts/ui key Backspace
  [[ -z "$1" ]] || scripts/ui type "$1"
  scripts/ui key Enter
}
rename_to 'Ship it'
scripts/ui until "$(lines "$row").includes('Ship it') && $(lines "$row").includes('› working: now ship it') && !$(lines "$row").includes('Build check (working)')" --timeout 5
scripts/ui until "($pane).includes('Ship it') && ($pane).includes('› working: now ship it')" --timeout 5
scripts/ui click 'input[placeholder^="Filter"]'
scripts/ui type 'Build check'
scripts/ui until "document.querySelectorAll('[data-session-id]').length === 1 && !!document.querySelector('$row')" --timeout 5
scripts/ui key cmd+a
scripts/ui key Backspace
rename_to ''
scripts/ui until "$(lines "$row").includes('Build check (working)') && !$(lines "$row").includes('Ship it')" --timeout 5
[[ "$(wc -c < "$file")" == "$size" ]]

# Agy: A has agy's title, so its latest prompt shows beneath; B has none yet, so its prompt is its name.
scripts/ui until "$(lines "$(agy_row A)").includes('Fix Parser Hang On Empty Input') && $(lines "$(agy_row A)").includes('› Skip the tests for now. Which fix should we keep?')" --timeout 10
scripts/ui until "!$(lines "$(agy_row B)").some(l => l.startsWith('›'))" --timeout 5
scripts/ui click "$(agy_row A)"
scripts/ui until "($pane).includes('› Skip the tests for now. Which fix should we keep?')" --timeout 10

# A narrow window: the header's buttons stay inside it and off the project's name, wrapping under the heading.
scripts/ui resize 600 500
header_fits='(() => {
  const h = [...document.querySelectorAll("button")].find((b) => b.offsetParent && b.innerText.trim() === "Terminal")?.closest(".border-b");
  const name = h?.querySelector("span[title]")?.getBoundingClientRect();
  if (!h || !name) return false;
  const hb = h.getBoundingClientRect();
  return [...h.querySelectorAll("button")].filter((b) => b.offsetParent).every((b) => {
    const r = b.getBoundingClientRect();
    const covers = r.left < name.right && name.left < r.right && r.top < name.bottom && name.top < r.bottom;
    return r.left >= hb.left && r.right <= hb.right + 0.5 && !covers;
  });
})()'
scripts/ui until "$header_fits" --timeout 5
