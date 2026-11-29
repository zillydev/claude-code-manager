#!/usr/bin/env bash
# Proof: a message bookmarked from its right-click menu shows ⚑, the ⚑ tab previews each bookmark as it is added, and a new window's ⚑ tab lists it and opens it there.
# fixture: scripts/fork-fixture.sh
set -euo pipefail

# Session and message ids as scripts/fork-fixture.sh derives them.
uid() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("6f6b5e2a-8a51-4a4e-9a7e-0f0f0f0f0f0f"), sys.argv[1]))' "$1"; }
msg="[data-msg-uuids~=\"$(uid A-u3)\"]"
question='Question 3: how does step 3 of the build work?'

scripts/ui focus
scripts/ui click "[data-session-id=\"$(uid session-A)\"]"
scripts/ui wait "$msg" --timeout 10
scripts/ui click --right "text=$question"
scripts/ui wait 'text=Bookmark' --timeout 5
scripts/ui click 'text=Bookmark'
scripts/ui until "document.querySelector('$msg').innerText.includes('⚑')" --timeout 5

# A second bookmark in a session the ⚑ tab has already listed gets its own preview.
answer='Answer 3. Step 3 reads its inputs'
listed() { scripts/ui until "[...document.querySelectorAll('button')].some((b) => b.offsetParent && b.innerText.startsWith('⚑') && b.innerText.includes('$1'))" --timeout 5; }
scripts/ui key cmd+2
listed "$question"
scripts/ui key cmd+1
scripts/ui click --right "text=$answer"
scripts/ui wait 'text=Bookmark' --timeout 5
scripts/ui click 'text=Bookmark'
scripts/ui key cmd+2
listed "$answer"
scripts/ui key cmd+1

# A new window reads bookmarks back from the backend, not from the first window's state.
scripts/ui key cmd+n
scripts/ui -w win-1 wait 'text=Select a session to view' --timeout 10
scripts/ui -w win-1 key cmd+2
scripts/ui -w win-1 click "text=$question"
scripts/ui -w win-1 until "(() => {
  const el = document.querySelector('$msg');
  if (!el) return false;
  const r = el.getBoundingClientRect();
  return r.top >= 0 && r.bottom <= innerHeight;
})()" --timeout 10
