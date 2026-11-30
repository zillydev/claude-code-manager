#!/usr/bin/env bash
# Proof: an alias, tag, note and bookmark set in one window show in a second, its edits show back in the first, two edits made at once from both windows both stay, and a restart keeps them all.
# fixture: scripts/fork-fixture.sh
set -euo pipefail

uid() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("6f6b5e2a-8a51-4a4e-9a7e-0f0f0f0f0f0f"), sys.argv[1]))' "$1"; }
A="[data-session-id=\"$(uid session-A)\"]"
B="[data-session-id=\"$(uid session-B)\"]"
C="[data-session-id=\"$(uid session-C)\"]"
question='Question 3: how does step 3 of the build work?'
config="$(scripts/agent-app.sh paths | sed -n 's/^config=//p')"
W=(scripts/ui -w win-1)

# Page expressions: sidebar row ROW shows TEXT; ROW carries the note TEXT (its ✎ icon's title).
row_has() { printf "(document.querySelector('%s')?.innerText ?? '').includes('%s')" "$1" "$2"; }
noted() { printf "!!document.querySelector('%s [title=\"%s\"]')" "$1" "$2"; }

rename() { # WINDOW-ARGS… -- ROW NAME
  local ui=() row name
  while [[ "$1" != -- ]]; do ui+=("$1"); shift; done
  row=$2 name=$3
  "${ui[@]}" click --right "$row"
  "${ui[@]}" click 'text=Rename'
  "${ui[@]}" wait "$row input" --timeout 5
  "${ui[@]}" key cmd+a
  "${ui[@]}" key Backspace
  "${ui[@]}" type "$name"
  "${ui[@]}" key Enter
}
add_tag() {
  local ui=() row tag
  while [[ "$1" != -- ]]; do ui+=("$1"); shift; done
  row=$2 tag=$3
  "${ui[@]}" click --right "$row"
  "${ui[@]}" click 'text=Tags…'
  "${ui[@]}" wait 'input[placeholder^="Add a tag"]' --timeout 5
  "${ui[@]}" type "$tag"
  "${ui[@]}" key Enter
  "${ui[@]}" key Escape
}
note() {
  local ui=() row text
  while [[ "$1" != -- ]]; do ui+=("$1"); shift; done
  row=$2 text=$3
  "${ui[@]}" click --right "$row"
  "${ui[@]}" click 'text=Note…'
  "${ui[@]}" wait textarea --timeout 5
  "${ui[@]}" type "$text"
  "${ui[@]}" key cmd+Enter
}

scripts/ui focus
scripts/ui wait "$A" --timeout 10
rename scripts/ui -- "$A" 'Alias from main'
add_tag scripts/ui -- "$A" mtag
note scripts/ui -- "$A" 'note from main'
scripts/ui until "$(row_has "$A" 'Alias from main') && $(row_has "$A" mtag) && $(noted "$A" 'note from main')" --timeout 5
scripts/ui click "$A"
scripts/ui wait "text=$question" --timeout 10
scripts/ui click --right "text=$question"
scripts/ui click 'text=Bookmark'

# A second window opens on what the first one saved, its ⚑ tab included.
scripts/ui key cmd+n
"${W[@]}" focus
"${W[@]}" wait "$A" --timeout 10
"${W[@]}" until "$(row_has "$A" 'Alias from main') && $(row_has "$A" mtag) && $(noted "$A" 'note from main')" --timeout 5
"${W[@]}" key cmd+2
"${W[@]}" wait "text=$question" --timeout 5
"${W[@]}" key cmd+1

# Its edits reach the first window, which keeps its own.
rename "${W[@]}" -- "$B" 'Alias from win1'
add_tag "${W[@]}" -- "$A" wtag
scripts/ui focus
scripts/ui until "$(row_has "$B" 'Alias from win1') && $(row_has "$A" wtag) && $(row_has "$A" mtag) && $(row_has "$A" 'Alias from main') && $(noted "$A" 'note from main')" --timeout 5

# A tag taken off in the first window goes in the second, and the second's tag stays.
scripts/ui click --right "$A"
scripts/ui click 'text=Tags…'
scripts/ui click '[title="Remove tag mtag"]'
scripts/ui key Escape
"${W[@]}" until "!$(row_has "$A" mtag) && $(row_has "$A" wtag)" --timeout 5

# Two edits made at once, one from each window, both stay in both.
note scripts/ui -- "$B" 'race note' >/dev/null &
first=$!
rename "${W[@]}" -- "$C" 'race alias' >/dev/null &
second=$!
wait "$first"
wait "$second"
for w in main win-1; do
  scripts/ui -w "$w" until "$(noted "$B" 'race note') && $(row_has "$C" 'race alias') && $(row_has "$B" 'Alias from win1') && $(row_has "$A" wtag)" --timeout 5
done
[[ "$(find "$config" -name 'session-meta.json*.tmp' | wc -l | tr -d ' ')" == 0 ]]

# What both windows saved is what a restart reads back.
scripts/agent-app.sh restart --keep-state --sandbox "$PROOF_SANDBOX" --agy-sandbox "$PROOF_AGY_SANDBOX" --agy-home "$PROOF_AGY_HOME" >/dev/null
scripts/ui focus
scripts/ui wait "$A" --timeout 10
scripts/ui until "$(row_has "$A" 'Alias from main') && $(row_has "$A" wtag) && !$(row_has "$A" mtag) && $(noted "$A" 'note from main') && $(row_has "$B" 'Alias from win1') && $(noted "$B" 'race note') && $(row_has "$C" 'race alias')" --timeout 5
scripts/ui key cmd+2
scripts/ui wait "text=$question" --timeout 5
