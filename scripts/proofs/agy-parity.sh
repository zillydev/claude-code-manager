#!/usr/bin/env bash
# Proof: Antigravity CLI sessions list beside Claude Code's, open as transcripts with their fork lineage, and turn up in global find.

# fixture: scripts/fork-fixture.sh
# agy-fixture: scripts/agy-fixture.sh
set -euo pipefail

# Session ids as scripts/agy-fixture.sh derives them, and each step's message id as the app derives it from those.
session() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("a6f1c0de-7b1d-4c5e-9d2a-0a0a0a0a0a0a"), "session-" + sys.argv[1]))' "$1"; }
step() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("6167795f-7374-6570-5f6e-735f63636d31"), sys.argv[1] + ":" + sys.argv[2]))' "$(session "$1")" "$2"; }
row() { printf '[data-session-id="%s"]' "$(session "$1")"; }
msg() { printf '[data-msg-uuids~="%s"]' "$(step "$1" "$2")"; }
row_text() { scripts/ui js "document.querySelector('$(row "$1")').innerText"; }
on_screen() {
  scripts/ui until "(() => {
    const el = document.querySelector('$(msg "$1" "$2")');
    if (!el) return false;
    const r = el.getBoundingClientRect();
    return r.bottom > 0 && r.top < innerHeight;
  })()" --timeout 10
}

scripts/ui focus
scripts/ui wait "$(row A)" --timeout 10

# The sessions agy started in a terminal are listed beside Claude Code's; its subagent's conversation and the Desktop App's are not.
for s in B F Z; do scripts/ui wait "$(row "$s")" --timeout 5; done
scripts/ui wait 'text=C: try a streaming parser instead' --timeout 5
[[ "$(scripts/ui js "document.querySelectorAll('$(row SUB), $(row DESKTOP)').length")" == 0 ]]

# A row takes agy's title, or the prompt where agy has written none, and a fork names its parent.
[[ "$(row_text A)" == *"Fix Parser Hang On Empty Input"* && "$(row_text A)" == *"⑂ 1"* ]]
[[ "$(row_text B)" == *"List the files in src"* ]]
[[ "$(row_text F)" == *"⮌ from Fix Parser Hang On Empty Input"* ]]
[[ "$(row_text Z)" == *"(untitled)"* ]]

# A's prompt shows without agy's envelope, and its reply is one turn over the planner step and both results.
scripts/ui click "$(row A)"
scripts/ui wait "$(msg A 0)" --timeout 10
prompt="$(scripts/ui js "document.querySelector('$(msg A 0)').innerText")"
[[ "$prompt" == *"Fix the parser so empty input no longer hangs"* && "$prompt" != *USER_REQUEST* && "$prompt" != *ADDITIONAL_METADATA* ]]
[[ "$(scripts/ui js "document.querySelector('$(msg A 1)') === document.querySelector('$(msg A 3)')")" == true ]]

# Step 3 is the command Esc cancelled: agy kept it in its db and left it out of the transcript it exports.
scripts/ui click 'text=run_command:'
scripts/ui wait 'text=[Canceled by user]' --timeout 5

# A finished background command and a subagent's report show as notices, a reminder to the model as a system line.
scripts/ui wait 'text=Background task #8 completed' --timeout 5
scripts/ui wait 'text=Agent Researcher finished' --timeout 5
[[ "$(scripts/ui js "document.body.innerText.includes('system: Reminder: work efficiently')")" == true ]]

# The fork opens from the step it was cut at, and its own boundary opens the parent back at that step.
scripts/ui click 'button[title="Open Try a streaming parser instead of the early return"]'
scripts/ui wait "$(msg F 3)" --timeout 10
scripts/ui click 'button[title="Open Fix Parser Hang On Empty Input at the fork point"]'
on_screen A 2

# A session agy has written no step for opens empty.
scripts/ui click "$(row Z)"
scripts/ui until "[...document.querySelectorAll('span[title=\"(untitled)\"]')].some((e) => !e.closest('[data-session-id]')) && !document.querySelector('[data-msg-uuids]')" --timeout 10

# One search covers both tools' sessions, and a hit in an Agy session opens it on that message.
scripts/ui key cmd+3
scripts/ui click 'input[placeholder="Search all sessions…"]'
scripts/ui key cmd+a
scripts/ui type 'streaming parser'
scripts/ui key Enter
scripts/ui wait 'text=5 results' --timeout 10
scripts/ui wait 'text=A streaming parser would avoid the wait.' --timeout 5
scripts/ui click 'text=Try a streaming parser instead of the early return'
scripts/ui until "(() => {
  const el = document.querySelector('$(msg F 3)');
  const hit = CSS.highlights.get('cm-find-active');
  if (!el || !hit || hit.size !== 1) return false;
  const r = el.getBoundingClientRect();
  return r.top >= 0 && r.bottom <= innerHeight && el.contains([...hit][0].commonAncestorContainer);
})()" --timeout 10

# A bookmark on an Agy message lists in a new window's ⚑ tab by its text, read from the session's files, and opens there.
scripts/ui click --right "$(msg F 3)"
scripts/ui wait 'text=Bookmark' --timeout 5
scripts/ui click 'text=Bookmark'
scripts/ui until "document.querySelector('$(msg F 3)').innerText.includes('⚑')" --timeout 5
scripts/ui key cmd+n
scripts/ui -w win-1 wait 'text=Select a session to view' --timeout 10
scripts/ui -w win-1 key cmd+2
scripts/ui -w win-1 click 'text=Try a streaming parser instead of the early return'
scripts/ui -w win-1 until "(() => {
  const el = document.querySelector('$(msg F 3)');
  if (!el) return false;
  const r = el.getBoundingClientRect();
  return r.top >= 0 && r.bottom <= innerHeight;
})()" --timeout 10
