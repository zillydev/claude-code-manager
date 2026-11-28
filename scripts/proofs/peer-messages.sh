#!/usr/bin/env bash
# Proof: messages from teammates, subagents and other sessions render as ← rows without wrapper or preamble, never name the session in the sidebar, and find reaches into a collapsed one without tools.
# fixture: scripts/peer-fixture.sh
set -euo pipefail

sid=$(python3 -I -c 'import uuid; print(uuid.uuid5(uuid.UUID("3b7e9c1d-5f2a-4c6e-8b0d-4e4e4e4e4e4e"), "session"))')
scripts/ui focus
scripts/ui wait "[data-session-id=\"$sid\"]" --timeout 10
# The sidebar and header name the session by what the human typed, not by the last peer message.
[[ "$(scripts/ui js "document.querySelector('[data-session-id=\"$sid\"]').innerText")" == *"Create an agent team"* ]]
scripts/ui click "[data-session-id=\"$sid\"]"
scripts/ui wait 'text=HELLO' --timeout 10
for raw in 'Another Claude session' '<teammate-message' 'idle_notification' 'permission laundering'; do
  [[ "$(scripts/ui js "document.body.innerText.includes('$raw')")" == false ]]
done

# One row per message, in order; a subagent is named by its Agent call, a teammate tagged by its notice.
from='[...document.querySelectorAll("[data-seg-id$=\":peer-from\"]")]'
[[ "$(scripts/ui js "$from.map((e) => e.innerText).join('|')")" == '← greeter|← Audit the docs for stale links|← greeter|← Audit the docs for stale links|← greeter|← zillydev-e8' ]]
row() { scripts/ui js "$from[$1].closest('[data-msg-uuids]').innerText.replace(/\s+/g, ' ').trim()"; }
[[ "$(row 0)" == '← greeter teammate · idle HELLO 09:00 AM' ]]

# A peer row continues the reply it answers: under the assistant's text, a SendMessage row or another peer row it
# stacks as tightly as tool rows do.
scripts/ui js --body '
  const box = (e) => e.getBoundingClientRect();
  const peer = (i) => document.querySelectorAll("[data-seg-id$=\":peer-from\"]")[i].closest("[data-msg-uuids]").firstElementChild;
  const sends = [...document.querySelectorAll("[data-seg-id$=\":tool-name\"]")].filter((e) => e.innerText.startsWith("SendMessage")).map((e) => e.closest("button"));
  const spawned = [...document.querySelectorAll("p")].find((p) => p.innerText.startsWith("I spawned"));
  const gap = (a, b) => Math.round(box(b).top - box(a).bottom);
  const want = gap(sends[0], sends[1]);
  const got = { textToPeer: gap(spawned, peer(0)), sendToPeer: gap(sends[1], peer(2)), peerToPeer: gap(peer(2), peer(3)) };
  if (Object.values(got).some((g) => g !== want)) throw new Error(`peer rows stack looser than tool rows (${want}px): ${JSON.stringify(got)}`);
  return "stacked";'

# A long message shows its first line until opened, then its markdown.
[[ "$(row 1)" == '▸ ← Audit the docs for stale links subagent Heads-up from the docs audit: 3 links under docs/specs/ point at files that moved. 09:00 AM' ]]
scripts/ui click 'text=Heads-up from the docs audit: 3 links under docs/specs/ point at files that moved.'
scripts/ui wait 'text=Should I fix them or only report?' --timeout 5
[[ "$(scripts/ui js "document.querySelectorAll('[data-seg-id\$=\":peer-body\"] li').length")" == 3 ]]
scripts/ui click 'text=▾'
scripts/ui wait 'text=Should I fix them or only report?' --gone --timeout 5

# A one-paragraph message too long for its row is cut off and opens the same way.
last="$from[5].closest('[data-msg-uuids]')"
[[ "$(scripts/ui js "$last.innerText.trim().startsWith('▸')")" == true ]]
[[ "$(scripts/ui js "!!$last.querySelector('[data-seg-id\$=\":peer-body\"]')")" == false ]]
scripts/ui click 'text=← zillydev-e8'
scripts/ui until "$last.querySelector('[data-seg-id\$=\":peer-body\"]')?.innerText.includes('before I push.')" --timeout 5
scripts/ui click 'text=▾'
scripts/ui until "!$last.querySelector('[data-seg-id\$=\":peer-body\"]')" --timeout 5

# Find, with tools left out, opens the collapsed message at the match.
scripts/ui key cmd+f
scripts/ui click 'input[placeholder="Find in session"]'
scripts/ui type 'fork-ticks'
scripts/ui until "[...(CSS.highlights.get('cm-find-active') ?? [])][0]?.toString() === 'fork-ticks'" --timeout 5
scripts/ui wait 'text=Should I fix them or only report?' --timeout 5
scripts/ui key Escape
