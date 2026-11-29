#!/usr/bin/env bash
# Proof: an answered AskUserQuestion shows on the user's side as the whole question with every option, the picked ones and anything typed accented, and stays in Conversation mode and in find.
# fixture: scripts/ask-fixture.sh
set -euo pipefail

sid=$(python3 -I -c 'import uuid; print(uuid.uuid5(uuid.UUID("3f1a9d20-6b7e-4c11-9a2d-5e5e5e5e5e5e"), "session"))')
scripts/ui focus
scripts/ui click "[data-session-id=\"$sid\"]"
scripts/ui wait 'text=Only the version bump.' --timeout 10

bubbles='[...document.querySelectorAll("[data-seg-id$=\":ask-answer\"]")]'
picked() { scripts/ui js "$bubbles.map((b) => [...b.querySelectorAll('[data-answer-row=option][data-picked]')].map((r) => r.innerText.trim().replace(' — ', '|')))" | tr -d '\n '; }
expected='[["CHANGELOG.md|Onefileattheroot"],["macOS","Linux"],[]]'
[[ "$(picked)" == "$expected" ]]
# Every option shows without a click, with its description, the picked one's preview and a typed answer.
rows() { scripts/ui js "$bubbles.map((b) => [...b.querySelectorAll('[data-answer-row]')].map((r) => r.dataset.answerRow[0]).join(''))" | tr -d '\n '; }
[[ "$(rows)" == '["oo","ooooot","oo"]' ]]
for t in 'GitHub releases — Written per tag' 'Windows' '## Unreleased' 'attach the dSYMs too' 'Dismissed without an answer'; do
  [[ "$(scripts/ui js "$bubbles.some((b) => b.innerText.replace(/\n/g, ' ').includes('$t'))")" == true ]]
done
# Rows never touch: two picks next to each other are two highlights, not one block.
[[ "$(scripts/ui js "[...document.querySelectorAll('[data-answer-options]')].every((l) => [...l.querySelectorAll('[data-answer-row]')].every((r, i, rs) => i === 0 || r.getBoundingClientRect().top - rs[i - 1].getBoundingClientRect().bottom >= 2))")" == true ]]
# The question reads at the size and weight of message text, not as a caption.
q="[...document.querySelector('[data-seg-id\$=\":ask-answer\"]').querySelectorAll('span')].find((e) => e.innerText.trim() === 'Where should release notes live?')"
u="document.querySelector('[data-seg-id\$=\":user-text\"]')"
[[ "$(scripts/ui js "getComputedStyle($q).fontSize === getComputedStyle($u).fontSize && +getComputedStyle($q).fontWeight >= 500")" == true ]]
# Right-aligned like the user's own messages: each answer ends where a user bubble ends.
[[ "$(scripts/ui js "(() => { const r = $u.getBoundingClientRect().right; return $bubbles.every((b) => Math.abs(b.getBoundingClientRect().right - r) < 2) })()")" == true ]]
# A question with no answer keeps the tool row: no host runs this session, so no card waits on it.
scripts/ui wait 'text=Bump to which version?' --timeout 5

# Conversation hides tool calls but keeps the answers, and drops the unanswered card.
scripts/ui click 'text=Default'
scripts/ui click 'text=Conversation'
scripts/ui wait 'text=Bump to which version?' --gone --timeout 5
[[ "$(picked)" == "$expected" ]]

# Find matches an option nobody picked, with tool calls left out of the search.
scripts/ui key cmd+f
scripts/ui click 'input[placeholder="Find in session"]'
scripts/ui type 'Written per tag'
scripts/ui until '!document.querySelector("button[title^=\"Next match\"]").disabled' --timeout 5
scripts/ui key Escape
