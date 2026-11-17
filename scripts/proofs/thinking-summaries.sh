#!/usr/bin/env bash
# Proof: a summary tagged `narration` shows as a `· summary` line, one tagged `thinking` as a dim `∴` line, collapsed until clicked or found.
# fixture: scripts/narration-fixture.sh
set -euo pipefail

sid=$(python3 -I -c 'import uuid; print(uuid.uuid5(uuid.UUID("9b2e4c71-0d3a-4f58-8e6b-7c7c7c7c7c7c"), "session"))')
scripts/ui focus
scripts/ui click "[data-session-id=\"$sid\"]"
scripts/ui wait 'text=The linker flags were stale.' --timeout 10

summary='[data-seg-id$=":thinking-summary"]'
row="document.querySelector('$summary').closest('[role=button]')"
[[ "$(scripts/ui eval "document.querySelector('[data-seg-id\$=\":narration\"]').innerText.replace(/\\s+/g, ' ').trim()")" \
  == "Tagged narration: the linker step looks wrong. · summary" ]]
[[ "$(scripts/ui eval "$row.innerText.replace(/\\s+/g, ' ').trim()")" == "▸ ∴ Tagged thinking: I'm switching to the repo"* ]]
color() { scripts/ui eval "getComputedStyle(document.querySelector('[data-seg-id\$=\":$1\"] p')).color"; }
[[ "$(color thinking-summary)" != "$(color assistant-text)" ]]

# Collapsed to one line; a click opens it and another closes it.
one_line="$row.getAttribute('aria-expanded') === 'false' && $row.getBoundingClientRect().height < 30"
scripts/ui until "$one_line" --timeout 5
scripts/ui click "$summary"
scripts/ui until "$row.getAttribute('aria-expanded') === 'true' && $row.getBoundingClientRect().height > 60" --timeout 5
scripts/ui click "$summary"
scripts/ui until "$one_line" --timeout 5

# Find opens it on a match past the clipped line, and closing find folds it back.
scripts/ui key cmd+f
scripts/ui click 'input[placeholder="Find in session"]'
scripts/ui type zebrafish
scripts/ui until "$row.getAttribute('aria-expanded') === 'true'" --timeout 5
scripts/ui key Escape
scripts/ui until "$one_line" --timeout 5
