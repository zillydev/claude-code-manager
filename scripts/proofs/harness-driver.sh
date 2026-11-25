#!/usr/bin/env bash
# Proof: the driver's verbs act as a user does: wheel, drag, hover and unhover, compose, paste, drop, Copy and ⌘C (never the system pasteboard), element snaps, frames.
# fixture: scripts/fork-fixture.sh
set -euo pipefail

uid() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("6f6b5e2a-8a51-4a4e-9a7e-0f0f0f0f0f0f"), sys.argv[1]))' "$1"; }
row() { printf '[data-session-id="%s"]' "$(uid "session-$1")"; }
filter='input[placeholder^="Filter"]'
menu_shown="document.querySelector('$(row B) button[title=\"Session actions\"]')?.checkVisibility({ opacityProperty: true, visibilityProperty: true }) === true"
scroller='document.querySelector("[data-seg-id]").closest(".overflow-y-auto")'
file="$(mktemp -d)/notes.txt"
printf 'proof notes\n' >"$file"
trap 'rm -rf "${file%/*}"' EXIT

scripts/ui focus
scripts/ui wait "$(row B)" --timeout 10
pasteboard_before="$(scripts/ui pasteboard)"

# Hover: a real :hover reveals the row's ⋯, and unhover hides it.
[[ "$(scripts/ui js "$menu_shown")" == false ]]
scripts/ui hover "$(row B)"
[[ "$(scripts/ui js "$menu_shown")" == true ]]
scripts/ui unhover
[[ "$(scripts/ui js "$menu_shown")" == false ]]
[[ "$(scripts/ui js '[...document.querySelectorAll(":hover")].length')" == 0 ]]

# Wheel: native events scroll the long transcript, and the page hears them as trusted.
scripts/ui click "$(row A)"
scripts/ui wait '[data-seg-id]' --timeout 10
scripts/ui js --body 'window.__wheels = []; addEventListener("wheel", (e) => __wheels.push(e.isTrusted), { capture: true, passive: true }); return 1'
top="$(scripts/ui js "Math.round($scroller.scrollTop)")"
at="$(scripts/ui js --body "const r = $scroller.getBoundingClientRect(); return Math.round(r.left + r.width / 2) + ',' + Math.round(r.top + r.height / 2)")"
[[ "$(scripts/ui scroll "$at" --by -240)" == "scrolled -240px" ]]
[[ "$(scripts/ui js "Math.round($scroller.scrollTop)")" == "$((top - 240))" ]]
scripts/ui until '__wheels.length > 0 && __wheels.every(Boolean)' --timeout 2

# Frames: a scroll during the run shows in the log's scroll positions.
log="$(scripts/ui frames --mark '[data-seg-id$=user-text]' --until '(() => { if (!window.__moved) { window.__moved = 1; '"$scroller"'.scrollTop -= 100; } return window.__moved++ > 3; })()' --timeout 5)"
python3 -I - "$log" <<'PY'
import json, sys
log = json.load(open(sys.argv[1]))
tops = {f["scroll"]["top"] for f in log["frames"]}
assert len(tops) >= 2, tops
assert any(b["kind"] == "user-text" and b["key"] for f in log["frames"] for b in f["boxes"]), "no marked rows"
PY

# Drag: across a prompt's text, a selection follows the pointer.
scripts/ui js 'getSelection().removeAllRanges()'
# A prompt whose two ends are on top where the drag lands: the details panel and the composer sit over the scroller.
ends="$(scripts/ui js --body 'const ends = (e) => { const r = e.getBoundingClientRect(); return [Math.round(r.left + 6), Math.round(r.top + r.height / 2), Math.round(r.right - 6)]; };
  const el = [...document.querySelectorAll("[data-seg-id$=user-text]")].find((e) => { const [x0, y, x1] = ends(e); return [x0, x1].every((x) => e.contains(document.elementFromPoint(x, y))); });
  return ends(el).join(" ")')"
read -r x0 y x1 <<<"$ends"
scripts/ui drag "$x0,$y" "$x1,$y" --steps 6
[[ "$(scripts/ui js 'String(getSelection())')" == Question*"of the build work"* ]]

# An element snap is the element's box, at the window's scale.
snap="$(scripts/ui snap --element "$(row B)" | cut -d' ' -f1)"
python3 -I - "$snap" "$(scripts/ui js --body "const r = document.querySelector('$(row B)').getBoundingClientRect(); return r.width + ' ' + r.height")" <<'PY'
import struct, sys
with open(sys.argv[1], "rb") as f:
    w, h = struct.unpack(">II", f.read(24)[16:24])
bw, bh = (float(v) for v in sys.argv[2].split())
assert abs(w - 2 * bw) <= 2 and abs(h - 2 * bh) <= 2, (w, h, bw, bh)
PY

# Compose, paste and drop on the sidebar filter: a listener sees composition, the pasted file and the dropped one.
scripts/ui js --body "window.__seen = []; const i = document.querySelector('$filter');
  for (const t of ['compositionstart', 'compositionupdate', 'compositionend']) i.addEventListener(t, (e) => __seen.push(t + ':' + e.data));
  for (const t of ['paste', 'drop']) i.addEventListener(t, (e) => { const dt = e.clipboardData || e.dataTransfer;
    __seen.push(t + ':' + [...dt.files].map((f) => f.name + '/' + f.type + '/' + f.size).join()); if (t === 'drop') e.preventDefault(); });
  i.addEventListener('dragover', (e) => e.preventDefault()); return 1"
scripts/ui compose "$filter" '日本' --steps に にほ
[[ "$(scripts/ui js "document.querySelector('$filter').value")" == 日本 ]]
[[ "$(scripts/ui js '__seen.join("|")')" == "compositionstart:|compositionupdate:に|compositionupdate:にほ|compositionend:日本" ]]
scripts/ui key cmd+a
scripts/ui key Backspace
scripts/ui paste "$filter" --text 'step 7' --file "$file"
[[ "$(scripts/ui js "document.querySelector('$filter').value")" == "step 7" ]]
[[ "$(scripts/ui drop "$filter" --file "$file")" == *'"accepted": true'* ]]
[[ "$(scripts/ui js '__seen.slice(-2).join("|")')" == "paste:notes.txt/text/plain/12|drop:notes.txt/text/plain/12" ]]

# Copy and ⌘C reach scripts/ui clipboard, ⌘V is refused, and the system pasteboard never changes.
scripts/ui key cmd+a
scripts/ui key Backspace
scripts/ui wait "$(row B)" --timeout 5
scripts/ui clipboard --clear
scripts/ui click --right "$(row B)"
scripts/ui click 'text=Copy link'
scripts/ui click "$filter"
scripts/ui type 'copied'
scripts/ui key cmd+a
scripts/ui key cmd+c
! scripts/ui key cmd+v
clip="$(scripts/ui clipboard)"
python3 -I - "$clip" "$(uid session-B)" <<'PY'
import json, sys
entries = [(e["via"], e["text"]) for e in json.loads(sys.argv[1])]
assert entries == [("writeText", f"claude-code-manager://session/{sys.argv[2]}"), ("⌘C", "copied")], entries
PY
[[ "$(scripts/ui pasteboard)" == "$pasteboard_before" ]]
