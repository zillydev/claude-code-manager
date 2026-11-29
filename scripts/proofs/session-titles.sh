#!/usr/bin/env bash
# Proof: a session is listed under its generated title with its latest prompt beneath, for Claude Code and Agy, live while it runs, a prompt starting with a tag included; an app rename sets an alias over it without touching the file; a right-to-left name and prompt keep their start in view in the row and the header; and its header fits a narrow window with its title still in view.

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
  local row=${2:-$row}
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

# A right-to-left name or prompt too long for its line keeps its first WORD whole inside the I-th shown match of SEL:
# the ellipsis squeezes the glyphs it hides to nothing, so a word it cut is narrower than unclipped.
starts_shown() {
  printf '(() => {
    const el = [...document.querySelectorAll(%s)].filter((e) => e.offsetParent)[%s], word = %s;
    const node = el && [...el.childNodes].find((n) => n.nodeType === 3 && n.data.includes(word));
    if (!node || el.scrollWidth <= el.clientWidth) return false;
    const box = () => {
      const r = document.createRange();
      r.setStart(node, node.data.indexOf(word));
      r.setEnd(node, node.data.indexOf(word) + word.length);
      return r.getBoundingClientRect();
    };
    const w = box(), b = el.getBoundingClientRect();
    el.style.textOverflow = "clip";
    const full = box().width;
    el.style.textOverflow = "";
    return w.width >= full - 1 && w.left >= b.left - 2 && w.right <= b.right + 2; // a glyph may overhang its box by a pixel
  })()' "'$1'" "$2" "'$3'"
}
rtl=$(claude_row rtl)
scripts/ui until "$(starts_shown "$rtl div.truncate" 0 'مرحبا بالعالم')" --timeout 5
fx rtl title
fx rtl followup
scripts/ui until "$(starts_shown "$rtl div.truncate" 0 'فحص البناء')" --timeout 8
scripts/ui until "$(starts_shown "$rtl div.truncate" 1 'شغّل سكربت')" --timeout 5
scripts/ui click "$rtl"
scripts/ui until "$(starts_shown 'span[title^="› شغّل"]' 0 'شغّل سكربت')" --timeout 10

# A prompt that starts with a tag is still what the user typed, so it names the session.
row=$(claude_row reply)
fx reply tagged
scripts/ui until "$(lines "$row").includes('<div> reply: why is this misaligned?')" --timeout 8
scripts/ui click "$row"
head="([...document.querySelectorAll('button')].find((b) => b.offsetParent && b.innerText.trim() === 'Terminal')?.closest('.border-b')?.innerText ?? '').split('\\n')"
scripts/ui until "$head.includes('<div> reply: why is this misaligned?') && !$head.includes('reply: run the build')" --timeout 10

# Agy: A has agy's title, so its latest prompt shows beneath; B has none yet, so its prompt is its name.
scripts/ui until "$(lines "$(agy_row A)").includes('Fix Parser Hang On Empty Input') && $(lines "$(agy_row A)").includes('› Skip the tests for now. Which fix should we keep?')" --timeout 10
scripts/ui until "!$(lines "$(agy_row B)").some(l => l.startsWith('›'))" --timeout 5
scripts/ui click "$(agy_row A)"
scripts/ui until "($pane).includes('› Skip the tests for now. Which fix should we keep?')" --timeout 10

# A fork's pill names its parent as the parent's own row does: by its alias once it has one.
scripts/ui until "$(lines "$(agy_row F)").some(l => l.endsWith('from Fix Parser Hang On Empty Input'))" --timeout 5
rename_to 'Parser work' "$(agy_row A)"
scripts/ui until "$(lines "$(agy_row F)").some(l => l.endsWith('from Parser work'))" --timeout 5
rename_to '' "$(agy_row A)"
scripts/ui until "$(lines "$(agy_row F)").some(l => l.endsWith('from Fix Parser Hang On Empty Input'))" --timeout 5

# A narrow window: the header's buttons stay inside it and off the project's name, wrapping under the heading, with
# Details shown (its toggle among them).
scripts/ui resize 600 500
scripts/ui click "$(claude_row working)"
scripts/ui until "($pane).includes('Build check (working)')" --timeout 10
scripts/ui click '[data-details-toggle]'
scripts/ui wait '[data-details-popover]' --timeout 5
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
# ...and the title keeps a few words in view: the buttons wrap under the heading before it shrinks below them.
title_room='(() => {
  const h = [...document.querySelectorAll("button")].find((b) => b.offsetParent && b.innerText.trim() === "Terminal")?.closest(".border-b");
  const title = h?.querySelector("span[dir=auto][title]");
  return !!title && title.getBoundingClientRect().width >= 96;
})()'
scripts/ui until "$title_room" --timeout 5
scripts/ui check layout
# The title is judged where the header truncates it but still has room to show it: at 600x500 it can shrink to nothing.
scripts/ui resize 1000 520
scripts/ui click "$rtl"
scripts/ui until "$(starts_shown 'span[title="فحص البناء والاختبارات في مشروع طويل الاسم جدا قبل الإصدار"]' 0 'فحص البناء')" --timeout 10
