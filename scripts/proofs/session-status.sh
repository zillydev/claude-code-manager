#!/usr/bin/env bash
# Proof: the sidebar dot runs while Claude works, goes unread for a reply, reads once opened.
# fixture: scripts/status-fixture.sh
set -euo pipefail
source scripts/proofs/lib/expect.sh

# Lines and cards carry a time S seconds from now: opening a session marks it seen up to now,
# and Claude's answer lands after that.
fx() { scripts/status-fixture.sh "$PROOF_SANDBOX" "$@" >/dev/null; }
id() { scripts/status-fixture.sh "$PROOF_SANDBOX" id "$1"; }
row() { printf '[data-session-id="%s"]' "$(id "$1")"; }
running='span[title="Claude is working in this session"]'
unread='span[title^="Unread"]'
# The poller reads the files every 3 s.
tick=8

scripts/ui focus
scripts/ui wait "$(row working)" --timeout 10
# A view on record before anything is opened (a web store another run wrote) makes "never opened" untrue below.
[[ "$(scripts/ui js "localStorage.getItem('cm:lastViewed') ?? '{}'")" == "{}" ]]

# Claude works in a session never opened here: the dot runs, then goes without claiming it unread, for a whole tick.
fx working prompt
scripts/ui wait "$(row working) $running" --timeout $tick
fx working reply
scripts/ui wait "$(row working) $running" --gone --timeout $tick
expect_exit 1 scripts/ui wait "$(row working) $unread" --timeout $tick

# A reply after you last looked is unread until you open the session, and stays read when you leave.
scripts/ui click "$(row reply)"
scripts/ui click "$(row working)"
fx reply prompt 1
fx reply reply 2
scripts/ui wait "$(row reply) $unread" --timeout $tick
scripts/ui click "$(row reply)"
scripts/ui wait "$(row reply) $unread" --gone --timeout 5
scripts/ui click "$(row working)"
expect_exit 1 scripts/ui wait "$(row reply) $unread" --timeout $tick
