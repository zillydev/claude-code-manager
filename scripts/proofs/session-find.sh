#!/usr/bin/env bash
# Proof: the session find bar searches once typing stops, so the prefixes of a typed phrase never match on the way.
# fixture: scripts/fork-fixture.sh
set -euo pipefail

uid() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("6f6b5e2a-8a51-4a4e-9a7e-0f0f0f0f0f0f"), sys.argv[1]))' "$1"; }
bar='input[placeholder="Find in session"]'
# Every match count the bar shows, in order: a search run per keystroke would leave one per prefix.
record() {
  scripts/ui eval --body "
    window.__counts = [];
    const bar = document.querySelector('$bar').parentElement;
    const note = () => { const t = bar.innerText.match(/\/(\d+)/)?.[1] ?? '0'; if (window.__counts.at(-1) !== t) window.__counts.push(t); };
    window.__countObs?.disconnect();
    window.__countObs = new MutationObserver(note);
    window.__countObs.observe(bar, { subtree: true, childList: true, characterData: true, attributes: true });
    note();
    return true" >/dev/null
}
counts() { scripts/ui eval 'window.__counts.join(",")'; }

scripts/ui focus
scripts/ui click "[data-session-id=\"$(uid session-A)\"]"
scripts/ui wait 'text=Question 7: how does step 7 of the build work?' --timeout 10
scripts/ui key cmd+f
scripts/ui wait "$bar" --timeout 5

record
scripts/ui type 'step 7 of'
scripts/ui until "CSS.highlights.get('cm-find-active')?.size === 1" --timeout 5
[[ "$(counts)" == "0,1" ]]

el="document.querySelector('[data-msg-uuids~=\"$(uid A-u7)\"]')"
scripts/ui until "$el.contains([...CSS.highlights.get('cm-find-active')][0].commonAncestorContainer)" --timeout 5

# Clearing the query drops the matches at once.
scripts/ui key cmd+a
scripts/ui key Backspace
scripts/ui until "!CSS.highlights.has('cm-find-active')" --timeout 5
