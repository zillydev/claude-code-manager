#!/usr/bin/env bash
# Proof: a global find result opens its session on that message with the find bar on the match, again for a second hit and a re-click.
# fixture: scripts/fork-fixture.sh
set -euo pipefail

# Session and message ids as scripts/fork-fixture.sh derives them.
uid() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("6f6b5e2a-8a51-4a4e-9a7e-0f0f0f0f0f0f"), sys.argv[1]))' "$1"; }
session_a="$(uid session-A)"
# The message is on screen and holds the find bar's active match.
landed() {
  scripts/ui until "(() => {
    const el = document.querySelector('[data-msg-uuids~=\"$(uid "$1")\"]');
    const hit = CSS.highlights.get('cm-find-active');
    if (!el || !hit || hit.size !== 1) return false;
    const r = el.getBoundingClientRect();
    return r.top >= 0 && r.bottom <= innerHeight && el.contains([...hit][0].commonAncestorContainer);
  })()" --timeout 10
}
search() {
  scripts/ui click 'input[placeholder="Search all sessions…"]'
  scripts/ui key cmd+a
  scripts/ui type "session:${session_a:0:8} $1"
  scripts/ui key Enter
  scripts/ui wait 'text=1 result' --timeout 10
}

scripts/ui focus
scripts/ui key cmd+3
search 'step 7 of the build'
scripts/ui click 'text=Question 7: how does step 7 of the build work?'
landed A-u7
[[ "$(scripts/ui eval 'document.querySelector("input[placeholder=\"Find in session\"]").value')" == "step 7 of the build" ]]

# A hit in the session already open scrolls to it.
search 'step 2 of the build'
scripts/ui click 'text=Question 2: how does step 2 of the build work?'
landed A-u2

# Clicking the same hit after scrolling away goes back to it.
scripts/ui click 'button[title="Scroll to latest"]'
scripts/ui until "document.querySelector('[data-msg-uuids~=\"$(uid A-u2)\"]').getBoundingClientRect().bottom < 0" --timeout 5
scripts/ui click 'text=Question 2: how does step 2 of the build work?'
landed A-u2
