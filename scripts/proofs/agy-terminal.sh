#!/usr/bin/env bash
# Proof: a session opened after another starts its own agy in the Terminal tab, which a reloaded page finds again, + New starts agy with the Settings flags, the tab binds to the conversation its first prompt makes, tails it live, closes cleanly, resumes, and stands back from an agy that holds a session elsewhere or a tab that resumes one already open.

# agy-fixture: scripts/agy-fixture.sh
set -euo pipefail

# scripts/fake-agy stands in for agy: it writes under $HOME, which the proof's copy gives agy as PROOF_AGY_HOME.
fake="$PWD/scripts/fake-agy"
session() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("a6f1c0de-7b1d-4c5e-9d2a-0a0a0a0a0a0a"), "session-" + sys.argv[1]))' "$1"; }
row() { printf '[data-session-id="%s"]' "$1"; }
selected() { scripts/ui until "document.querySelector('$(row "$1")')?.className.includes('border-l-[var(--color-accent)]')" --timeout 5; }
shown_terminal() { scripts/ui js '[...document.querySelectorAll(".xterm-rows")].filter((r) => r.offsetParent).map((r) => r.innerText).join("\n")'; }
prompt() {
  scripts/ui click '.xterm-screen' >/dev/null
  scripts/ui type "$1"
  scripts/ui key Enter
}
new_agy() {
  scripts/ui key cmd+1
  scripts/ui click 'button[title="Start a session with…"]'
  scripts/ui click 'text=New Agy session…'
  scripts/ui click 'input[placeholder="paste a directory path…"]'
  scripts/ui type "$PROOF_AGY_HOME"
  scripts/ui key Enter
  scripts/ui wait 'text=fake agy --dangerously-skip-permissions --mode plan --log-file' --timeout 10
}
outside=""
fifos="$(mktemp -d)"
trap 'kill "$outside" 2>/dev/null || true; rm -rf "$fifos"' EXIT

scripts/ui focus
scripts/ui wait "$(row "$(session A)")" --timeout 10

# Settings: the agy to run and the mode it runs in.
scripts/ui key cmd+,
scripts/ui click 'text=Antigravity (agy)'
scripts/ui click 'input[spellcheck="false"]'
scripts/ui type "$fake"
scripts/ui key Enter
scripts/ui wait "text=✓ Using $fake" --timeout 5
scripts/ui click 'text=Plan'
scripts/ui key Escape

# A session's Terminal tab starts its own agy even when another session was open first.
scripts/ui click "$(row "$(session A)")"
selected "$(session A)"
scripts/ui click "$(row "$(session F)")"
selected "$(session F)"
scripts/ui key cmd+e
scripts/ui wait "text=fake agy --conversation $(session F)" --timeout 10

# A new page finds that agy still running, and the agy repaints into its fresh xterm.
loaded="$(scripts/ui js 'performance.timeOrigin')"
scripts/ui js 'location.reload(), 1'
scripts/ui until "performance.timeOrigin > $loaded && !!document.querySelector('$(row "$(session F)")')" --timeout 20
scripts/ui focus
scripts/ui click "$(row "$(session F)")"
selected "$(session F)"
scripts/ui key cmd+e
scripts/ui wait "text=fake agy --conversation $(session F)" --timeout 10
scripts/ui wait 'text=Starting agy…' --gone --timeout 5
scripts/ui js 'document.querySelector("button[title=\"Close terminal session (stops agy)\"]").click(), 1'
scripts/ui wait 'text=[process exited]' --timeout 8
scripts/ui key cmd+e

# + New starts it in the chosen directory with those flags, and remembers agy for the next one.
new_agy
scripts/ui wait 'text=+ Agy' --timeout 5

# The first prompt makes the conversation: the tab binds to it, in place, and the row it gets is the one selected.
prompt "hello there"
scripts/ui wait 'text=replied in' --timeout 10
bound="$(shown_terminal | sed -n 's/.*replied in \([0-9a-f-]\{36\}\).*/\1/p' | head -1)"
[[ -n "$bound" ]]
scripts/ui wait "$(row "$bound")" --timeout 10
selected "$bound"
[[ "$(shown_terminal)" == *"fake agy --dangerously-skip-permissions"*"hello there"* ]]
[[ "$(scripts/ui js 'document.querySelectorAll(".xterm").length')" == 1 ]]

# Its transcript opens on Manager, and what agy writes next is tailed into it.
scripts/ui key cmd+e
scripts/ui wait 'text=echo: hello there' --timeout 10
scripts/ui key cmd+e
prompt "second prompt"
scripts/ui key cmd+e
scripts/ui wait 'text=echo: second prompt' --timeout 10

# Closing stops agy; Restart resumes the conversation, with no log of its own.
scripts/ui js 'document.querySelector("button[title=\"Close terminal session (stops agy)\"]").click(), 1'
scripts/ui key cmd+e
scripts/ui wait 'text=[process exited]' --timeout 8
scripts/ui click 'text=Restart'
scripts/ui wait "text=fake agy --conversation $bound --dangerously-skip-permissions --mode plan" --timeout 10

# An agy outside the app holds B: its terminal waits for it, and opens once it lets go.
b="$(session B)"
# Its banner comes once it holds the session's lock. Its stdin is a FIFO this script holds open, so it waits there.
mkfifo "$fifos/stdin"
exec 8< <(HOME="$PROOF_AGY_HOME" "$fake" --conversation "$b" <"$fifos/stdin")
outside=$!
exec 7>"$fifos/stdin"
read -r -u 8 _
scripts/ui click "$(row "$b")"
scripts/ui key cmd+e
scripts/ui wait 'text=An agy outside this app has this session open.' --timeout 10
pkill -f "conversation $b"
# Its output ends when it exits, and its lock with it.
cat <&8 >/dev/null
exec 7>&-
scripts/ui click 'text=Check again'
scripts/ui wait "text=fake agy --conversation $b" --timeout 10

# A new tab that resumes the conversation the first tab runs is held apart, and leads back to that tab.
new_agy
prompt "/resume $bound"
scripts/ui wait 'text=This tab resumed a conversation another tab already runs.' --timeout 10
scripts/ui click 'text=Switch to existing tab'
selected "$bound"
scripts/ui wait "text=fake agy --conversation $bound" --timeout 5
