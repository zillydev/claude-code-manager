#!/usr/bin/env bash
# Proof: Antigravity CLI sessions list beside Claude Code's under their own glyph and filter, open as transcripts with readable tool cards and their fork lineage, turn up in global find, fork from any step, and delete for good.

# fixture: scripts/fork-fixture.sh
# agy-fixture: scripts/agy-fixture.sh
set -euo pipefail
source scripts/proofs/lib/expect.sh

# Session ids as scripts/agy-fixture.sh derives them, and each step's message id as the app derives it from those.
session() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("a6f1c0de-7b1d-4c5e-9d2a-0a0a0a0a0a0a"), "session-" + sys.argv[1]))' "$1"; }
stepid() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("6167795f-7374-6570-5f6e-735f63636d31"), sys.argv[1] + ":" + sys.argv[2]))' "$1" "$2"; }
step() { stepid "$(session "$1")" "$2"; }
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
for s in B F Z R; do scripts/ui wait "$(row "$s")" --timeout 5; done
scripts/ui wait 'text=C: try a streaming parser instead' --timeout 5
[[ "$(scripts/ui js "document.querySelectorAll('$(row SUB), $(row DESKTOP)').length")" == 0 ]]

# A row takes agy's title, or the prompt where agy has written none, and a fork names its parent.
[[ "$(row_text A)" == *"Fix Parser Hang On Empty Input"* && "$(row_text A)" == *"⑂ 1"* ]]
[[ "$(row_text B)" == *"List the files in src"* ]]
[[ "$(row_text F)" == *"⮌ from Fix Parser Hang On Empty Input"* ]]
[[ "$(row_text Z)" == *"(untitled)"* ]]

# agy 1.5.18 blanks a resumed session's metadata and summary workspace; its project comes from its executor's.
[[ "$(row_text R)" == *"agy-fixture"* && "$(row_text R)" != *"(unknown)"* ]]

# Every row carries its CLI's glyph, and the provider filter narrows the list and the project menu to one CLI's.
count() { scripts/ui js "document.querySelectorAll('$1').length"; }
[[ "$(count '[data-session-id] [data-provider="agy"]')" == 5 && "$(count '[data-session-id] [data-provider="claude"]')" == 5 ]]
[[ "$(scripts/ui js "document.querySelector('$(row A) [data-provider]').title")" == "Antigravity CLI" ]]
scripts/ui click 'button[title="Provider: All providers"]'
scripts/ui click 'text=Antigravity (agy)'
scripts/ui wait 'text=5/10 sessions' --timeout 5
[[ "$(count '[data-session-id] [data-provider="claude"]')" == 0 ]]
scripts/ui click 'button[title="Filter by project"]'
scripts/ui wait '[role="menu"]' --timeout 5
menu="$(scripts/ui js "document.querySelector('[role=\"menu\"]').innerText")"
[[ "$menu" == *agy-fixture* && "$menu" != *fork-fixture* ]]
scripts/ui key Escape
scripts/ui click 'button[title="Clear all filters"]'
scripts/ui wait 'text=10/10 sessions' --timeout 5

# A's prompt shows without agy's envelope, and its reply is one turn over the planner step and both results.
scripts/ui click "$(row A)"
scripts/ui wait "$(msg A 0)" --timeout 10
prompt="$(scripts/ui js "document.querySelector('$(msg A 0)').innerText")"
[[ "$prompt" == *"Fix the parser so empty input no longer hangs"* && "$prompt" != *USER_REQUEST* && "$prompt" != *ADDITIONAL_METADATA* ]]
[[ "$(scripts/ui js "document.querySelector('$(msg A 1)') === document.querySelector('$(msg A 3)')")" == true ]]

# The header names agy, and its Details report no cache writes and resume with agy's own command.
scripts/ui click '[data-details-toggle]'
scripts/ui wait '[data-details-popover]' --timeout 5
[[ "$(scripts/ui js "document.querySelector('[data-provider]:not([data-session-id] *)').dataset.provider")" == agy ]]
[[ "$(scripts/ui js "document.body.innerText.includes('cache-w')")" == false ]]
[[ "$(scripts/ui js "document.querySelector('button[title^=\"Copy: \"]').title")" == "Copy: agy --conversation $(session A)" ]]

# agy's link to a file reads as its path from the workspace and its lines, as agy's CLI shows it, and opens nothing.
scripts/ui wait 'text=src/parser.rs:2-4' --timeout 5
[[ "$(scripts/ui js "[...document.querySelectorAll('a')].some((a) => a.textContent === 'parser.rs')")" == false ]]

# agy's edit reads as a diff and its command as a shell snippet, not as JSON.
scripts/ui click 'text=edit_file:'
scripts/ui wait 'text=+     if input.is_empty() {' --timeout 5
[[ "$(scripts/ui js "document.body.innerText.includes('\"Replacement\"')")" == false ]]

# Step 3 is the command Esc cancelled: agy kept it in its db and left it out of the transcript it exports.
scripts/ui click 'text=run_command:'
scripts/ui wait 'text=# Run the parser tests' --timeout 5
scripts/ui wait 'text=[Canceled by user]' --timeout 5

# The question agy asked shows as the user's answer, and the subagent it started as an agent call.
[[ "$(scripts/ui js "document.querySelector('[data-answer-row][data-picked]').innerText.trim()")" == "Return early on empty input" ]]
scripts/ui click 'text=invoke_subagent:'
scripts/ui wait 'text=Survey streaming parser crates and report the trade-offs.' --timeout 5
scripts/ui wait "text=launched in background · agent $(session SUB)" --timeout 5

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

# provider: keeps the search to one CLI's sessions, each result headed by its glyph.
scripts/ui click 'input[placeholder="Search all sessions…"]'
scripts/ui key cmd+a
scripts/ui type 'provider:agy streaming parser'
scripts/ui key Enter
scripts/ui wait 'text=C: try a streaming parser instead' --gone --timeout 10
scripts/ui wait 'text=A streaming parser would avoid the wait.' --gone --timeout 5
scripts/ui wait 'text=Try a streaming parser instead of the early return' --timeout 5

# A turn that only called a tool is found by that tool and shows as the call, since it has no text to excerpt.
scripts/ui key cmd+a
scripts/ui type 'tool:edit_file'
scripts/ui key Enter
scripts/ui wait 'text=2 results' --timeout 10
[[ "$(scripts/ui js "[...document.querySelectorAll('button')].filter((b) => b.innerText.includes('edit_file:') && b.innerText.includes('src/parser.rs') && !b.closest('[data-msg-uuids]')).length")" == 2 ]]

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

# The reply after A's subagent reported forks: the fork opens on its own copy of A, named as A's child, with the
# subagent's work as history under a new id, so the fork can't message A's subagent.
scripts/ui key cmd+1
scripts/ui click "$(row A)"
scripts/ui wait "$(msg A 14)" --timeout 10
scripts/ui click '[data-details-toggle]'
scripts/ui wait '[data-details-popover]' --timeout 5
scripts/ui click --right "$(msg A 14)"
scripts/ui click 'text=Fork from here'
# The popover closes when the pane moves to the fork; opened again, it names the fork.
scripts/ui wait '[data-details-popover]' --gone --timeout 10
scripts/ui click '[data-details-toggle]'
scripts/ui until "document.querySelector('button[title^=\"Copy: agy --conversation \"]')?.title.startsWith('Copy: agy --conversation ') && document.querySelector('button[title^=\"Copy: agy --conversation \"]').title !== 'Copy: agy --conversation $(session A)'" --timeout 10
fork="$(scripts/ui js "document.querySelector('button[title^=\"Copy: \"]').title.split(' ').pop()")"
[[ -f "$PROOF_AGY_SANDBOX/conversations/$fork.db" && -d "$PROOF_AGY_SANDBOX/brain/$fork" ]]
scripts/ui wait "[data-msg-uuids~=\"$(stepid "$fork" 14)\"]" --timeout 10
scripts/ui click 'text=invoke_subagent:'
scripts/ui wait 'text=launched in background · agent' --timeout 5
scripts/ui wait 'text=Agent Researcher finished' --timeout 5
[[ "$(scripts/ui js "document.body.innerText.includes('$(session SUB)')")" == false ]]
[[ "$(scripts/ui js "document.querySelectorAll('$(row SUB)').length")" == 0 ]]
scripts/ui wait 'text=FORKED FROM HERE' --timeout 5
scripts/ui wait "[data-session-id=\"$fork\"]" --timeout 10
[[ "$(scripts/ui js "document.querySelector('[data-session-id=\"$fork\"]').innerText")" == *"from Fix Parser Hang On Empty Input"* ]]
scripts/ui until "document.querySelector('$(row A)').innerText.includes('⑂ 2')" --timeout 8

# R's fork takes all of R's trajectories as its own, so it is R's child under R's project.
scripts/ui click "$(row R)"
scripts/ui wait "$(msg R 1)" --timeout 10
scripts/ui click --right "$(msg R 1)"
scripts/ui click 'text=Fork from here'
scripts/ui click '[data-details-toggle]'
scripts/ui until "document.querySelector('button[title^=\"Copy: agy --conversation \"]')?.title.startsWith('Copy: agy --conversation ') && document.querySelector('button[title^=\"Copy: agy --conversation \"]').title !== 'Copy: agy --conversation $(session R)'" --timeout 10
r_fork="$(scripts/ui js "document.querySelector('button[title^=\"Copy: \"]').title.split(' ').pop()")"
scripts/ui key Escape
scripts/ui wait '[data-details-popover]' --gone --timeout 5
[[ "$(sqlite3 "$PROOF_AGY_SANDBOX/conversations/$r_fork.db" "SELECT COUNT(*) FROM trajectory_meta WHERE cascade_id = '$(session R)'")" == 0 ]]
scripts/ui wait "[data-session-id=\"$r_fork\"]" --timeout 10
r_fork_row="$(scripts/ui js "document.querySelector('[data-session-id=\"$r_fork\"]').innerText")"
[[ "$r_fork_row" == *"from Plan The Lexer Rewrite"* && "$r_fork_row" == *"agy-fixture"* ]]

# Deleting an Agy session asks for a permanent delete, removes its files and stays gone past the next poll.
scripts/ui click --right "$(row B)"
scripts/ui click 'text=Delete'
scripts/ui wait 'text=Confirm permanent delete' --timeout 5
[[ "$(scripts/ui js "[...document.querySelectorAll('button[role=menuitem]')].find((b) => b.innerText === 'Confirm permanent delete').title")" == *"cannot be undone"* ]]
scripts/ui click 'text=Confirm permanent delete'
scripts/ui wait "$(row B)" --gone --timeout 10
[[ ! -e "$PROOF_AGY_SANDBOX/conversations/$(session B).db" && ! -e "$PROOF_AGY_SANDBOX/brain/$(session B)" ]]
expect_exit 1 scripts/ui wait "$(row B)" --timeout 8

# A selection of both tools' sessions counts the ones deleted for good.
scripts/ui click "$(row Z)"
claude_row="$(scripts/ui js "document.querySelector('[data-session-id] [data-provider=\"claude\"]').closest('[data-session-id]').dataset.sessionId")"
scripts/ui click --mods cmd "[data-session-id=\"$claude_row\"]"
scripts/ui wait 'text=2 selected' --timeout 5
scripts/ui click --right "$(row Z)"
scripts/ui wait 'text=Delete 2 (1 permanent)' --timeout 5
scripts/ui key Escape
scripts/ui click 'text=Clear'

# A session an agy process has open is not deleted: the error says so and the session stays open. It still forks.
held="$(mktemp -d)"
mkfifo "$held/fifo"
python3 -I -c 'import fcntl, signal, sys; f = open(sys.argv[1]); fcntl.flock(f, fcntl.LOCK_EX); print("held", flush=True); signal.pause()' \
  "$PROOF_AGY_SANDBOX/presence/$(session F).lock" >"$held/fifo" &
holder=$!
trap 'kill "$holder" 2>/dev/null || true; rm -rf "$held"' EXIT
read -r _ <"$held/fifo"
scripts/ui click "$(row F)"
scripts/ui wait "$(msg F 3)" --timeout 10
scripts/ui click --right "$(row F)"
scripts/ui click 'text=Delete'
scripts/ui click 'text=Confirm permanent delete'
scripts/ui wait "text=Cannot delete session $(session F): it is currently open in an external Antigravity CLI process. Close it first." --timeout 10
[[ -f "$PROOF_AGY_SANDBOX/conversations/$(session F).db" ]]
scripts/ui wait "$(msg F 3)" --timeout 5
scripts/ui click 'text=dismiss'
scripts/ui click --right "$(msg F 4)"
scripts/ui click 'text=Fork from here'
scripts/ui click '[data-details-toggle]'
scripts/ui until "document.querySelector('button[title^=\"Copy: agy --conversation \"]')?.title.startsWith('Copy: agy --conversation ') && document.querySelector('button[title^=\"Copy: agy --conversation \"]').title !== 'Copy: agy --conversation $(session F)'" --timeout 10
f_fork="$(scripts/ui js "document.querySelector('button[title^=\"Copy: \"]').title.split(' ').pop()")"
scripts/ui key Escape
scripts/ui wait '[data-details-popover]' --gone --timeout 5
[[ "$(sqlite3 "$PROOF_AGY_SANDBOX/conversations/$f_fork.db" "SELECT COUNT(*) FROM steps")" == 5 ]]
scripts/ui wait "[data-session-id=\"$f_fork\"]" --timeout 10
kill "$holder"

# Deleting the open session closes it.
scripts/ui click "$(row Z)"
scripts/ui click --right "$(row Z)"
scripts/ui click 'text=Delete'
scripts/ui click 'text=Confirm permanent delete'
scripts/ui wait "$(row Z)" --gone --timeout 10
scripts/ui wait 'text=Select a session to view' --timeout 5
