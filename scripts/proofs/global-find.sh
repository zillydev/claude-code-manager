#!/usr/bin/env bash
# Proof: a global find result opens its session on that message with the find bar on the match, again for a second hit, a re-click and a hit found while its Terminal tab shows; a hit in a session that fits the window (scripts/short-fixture.sh) shows no jump button, and one on a rewound branch says where it went; an out-of-range date errors inline; long tags wrap under a result's session title, leaving the pane unscrolled.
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
search_all() {
  scripts/ui click 'input[placeholder="Search all sessions…"]'
  scripts/ui key cmd+a
  scripts/ui type "$1"
  scripts/ui key Enter
  scripts/ui wait 'text=1 result' --timeout 10
}
no_jump_buttons() { [[ "$(scripts/ui js 'document.querySelectorAll("button[title=\"Scroll to latest\"], button[title=\"Scroll to top\"]").length')" == 0 ]]; }
search() { search_all "session:${session_a:0:8} $1"; }

scripts/ui focus
scripts/ui key cmd+3
search 'step 7 of the build'
scripts/ui click 'text=Question 7: how does step 7 of the build work?'
landed A-u7
[[ "$(scripts/ui js 'document.querySelector("input[placeholder=\"Find in session\"]").value')" == "step 7 of the build" ]]

# A hit in the session already open scrolls to it.
search 'step 2 of the build'
scripts/ui click 'text=Question 2: how does step 2 of the build work?'
landed A-u2

# Clicking the same hit after scrolling away goes back to it.
scripts/ui click 'button[title="Scroll to latest"]'
scripts/ui until "document.querySelector('[data-msg-uuids~=\"$(uid A-u2)\"]').getBoundingClientRect().bottom < 0" --timeout 5
scripts/ui click 'text=Question 2: how does step 2 of the build work?'
landed A-u2

# Long tags wrap under a session header's title instead of pushing it out and the pane sideways.
scripts/ui key cmd+1
scripts/ui click --right "[data-session-id=\"$session_a\"]"
scripts/ui click 'text=Tags…'
for tag in release-checklist-q4-followups billing-and-auth-services-migration; do
  scripts/ui click 'input[placeholder^="Add a tag"]'
  scripts/ui type "$tag"
  scripts/ui key Enter
done
scripts/ui key Escape
scripts/ui key cmd+3
search 'step 7 of the build'
scripts/ui until "(() => {
  const pane = [...document.querySelectorAll('button')].find((b) => b.textContent.includes('Question 7: how does step 7'))?.closest('.overflow-y-auto');
  const title = pane && [...pane.querySelectorAll('*')].find((e) => !e.children.length && e.textContent === 'Question 19: how does step 19 of the build work?');
  const chips = pane ? [...pane.querySelectorAll('span')].filter((e) => !e.children.length && e.textContent === 'billing-and-auth-services-migration') : [];
  return !!title && title.getBoundingClientRect().width > 100 && chips.length === 1 && pane.scrollWidth <= pane.clientWidth;
})()" --timeout 10

# An out-of-range date errors as a malformed one does, instead of rolling over into a later date.
scripts/ui click 'input[placeholder="Search all sessions…"]'
scripts/ui key cmd+a
scripts/ui type 'before:2026-13-45 Question'
scripts/ui key Enter
scripts/ui wait 'text=before: expects yyyy-mm-dd or yyyy-mm-ddThh:mm, got "2026-13-45"' --timeout 5
[[ "$(scripts/ui js '/before: \d/.test(document.querySelector("input[placeholder=\"Search all sessions…\"]").closest(".border-b").innerText)')" == false ]]
# A date's chip names the day typed: the copy's Date and its formatters share one zone (UTC), east of UTC too.
scripts/ui key cmd+a
scripts/ui type 'after:2026-02-28 Question'
scripts/ui key Enter
scripts/ui wait 'text=after: 2/28/2026' --timeout 5

# A hit found while the session shows its Terminal tab lands once the transcript is shown again.
scripts/ui key cmd+e
scripts/ui until "document.querySelector('[data-msg-uuids~=\"$(uid A-u2)\"]').offsetParent === null" --timeout 5
search 'step 7 of the build'
scripts/ui click 'text=Question 7: how does step 7 of the build work?'
scripts/ui key cmd+e
landed A-u7

# A hit in a session that fits the viewport opens with neither jump button: there is nothing to scroll to.
scripts/short-fixture.sh "$PROOF_SANDBOX"
scripts/ui key cmd+1
scripts/ui wait "[data-session-id=\"$(uid session-short)\"]" --timeout 10
scripts/ui key cmd+3
search_all 'short answer'
scripts/ui click 'text=A short answer.'
landed short-a
no_jump_buttons

# A hit on a branch the session rewound away from opens the session, says where the message went, and shows no
# jump button either.
scripts/ui key cmd+3
search_all 'quagga'
scripts/ui click 'text=An abandoned quagga follow-up'
scripts/ui wait 'text=A kept reply.' --timeout 10
scripts/ui wait 'text=That message is on a branch this session rewound away from.' --timeout 5
scripts/ui wait 'text=Show this branch' --timeout 5
no_jump_buttons
