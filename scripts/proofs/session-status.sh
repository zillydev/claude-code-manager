#!/usr/bin/env bash
# Proof: the sidebar dot runs while Claude works, goes unread for a reply or each permission card, reads once opened.
# fixture: scripts/status-fixture.sh
set -euo pipefail

# Lines and cards carry a time S seconds from now: opening a session marks it seen up to now,
# and Claude's answer lands after that.
fx() { scripts/status-fixture.sh "$PROOF_SANDBOX" "$@" >/dev/null; }
id() { scripts/status-fixture.sh "$PROOF_SANDBOX" id "$1"; }
row() { printf '[data-session-id="%s"]' "$(id "$1")"; }
card() {
  printf '{"ts":%s,"event":"PermissionRequest","sid":"%s","tool":"Bash"}\n' "$(($(date +%s) + $2))" "$(id "$1")" \
    >>"$PROOF_CONFIG/hook-events.ndjson"
}
running='span[title="Claude is working in this session"]'
unread='span[title^="Unread"]'
# The poller reads the files every 3 s.
tick=8

scripts/ui focus
scripts/ui wait "$(row working)" --timeout 10

# Claude works in a session never opened here: the dot runs, then goes without claiming it unread.
fx working prompt
scripts/ui wait "$(row working) $running" --timeout $tick
fx working reply
scripts/ui wait "$(row working) $running" --gone --timeout $tick
[[ "$(scripts/ui eval "document.querySelectorAll('$(row working) $unread').length")" == 0 ]]

# A reply after you last looked is unread until you open the session, and stays read when you leave.
scripts/ui click "$(row reply)"
scripts/ui click "$(row working)"
fx reply prompt 1
fx reply reply 2
scripts/ui wait "$(row reply) $unread" --timeout $tick
scripts/ui click "$(row reply)"
scripts/ui wait "$(row reply) $unread" --gone --timeout 5
scripts/ui click "$(row working)"
! scripts/ui wait "$(row reply) $unread" --timeout $tick

# Each permission card is your turn, the second in the same reply included.
scripts/ui click "$(row cards)"
scripts/ui click "$(row working)"
fx cards prompt 1
fx cards tool 2
card cards 2
scripts/ui wait "$(row cards) $unread" --timeout $tick
fx cards result 3
scripts/ui wait "$(row cards) $running" --timeout $tick
fx cards tool 4
card cards 4
scripts/ui wait "$(row cards) $unread" --timeout $tick
