#!/usr/bin/env bash
# Proof: chat and Antigravity sessions share one host pool: an Agy session gets no composer, a Claude session's terminal mounts after another session was open, a prompt sent the moment a terminal is handed back lands, and deleting a chat-hosted session leaves no claude behind. agy-terminal.sh proves + New for Agy.

# fixture: scripts/chat-fixture.sh
# agy-fixture: scripts/agy-fixture.sh
# config: {"sessions":{"chatPaneEnabled":true}}
set -euo pipefail
source scripts/proofs/lib/expect.sh

sid=$(python3 -I -c 'import uuid; print(uuid.uuid5(uuid.UUID("7d2e4b91-3c5a-4f08-8e6d-1b1b1b1b1b1b"), "session"))')
agy() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("a6f1c0de-7b1d-4c5e-9d2a-0a0a0a0a0a0a"), "session-" + sys.argv[1]))' "$1"; }
row() { printf '[data-session-id="%s"]' "$1"; }
box='[data-chat-composer] textarea'
settled() { printf '[...document.querySelectorAll("[data-seg-id$=\\":assistant-text\\"]")].filter((e) => !e.closest("[data-chat-live]") && e.innerText.includes(%s)).length' "$1"; }
send() { scripts/ui click "$box"; scripts/ui type "$1"; scripts/ui key Enter; }
hosted_by() { scripts/ui until "document.querySelector('main').dataset.host === '$1'" --timeout 8; }
terminal_shows() { printf '[...document.querySelectorAll(".xterm-rows")].some((r) => r.innerText.includes(%s))' "$1"; }
# The stand-in runs with the session id in its argv, as a chat host or as the Terminal tab's TUI.
running() { pgrep -f "fake-claude.*$sid" >/dev/null; }

scripts/ui focus
scripts/ui wait "$(row "$sid")" --timeout 10

# An Agy session shows its transcript and offers no composer.
scripts/ui click "$(row "$(agy B)")"
scripts/ui until "document.querySelectorAll('[data-seg-id]').length > 0" --timeout 10
[[ "$(scripts/ui js 'document.querySelectorAll("[data-chat-composer]").length')" == 0 ]]

# A Claude Code session chats; its Terminal tab, opened after another session, mounts a terminal of its own.
scripts/ui click "$(row "$sid")"
scripts/ui wait "$box" --timeout 10
send 'hello there'
scripts/ui until "$(settled '"Echo: hello there"') >= 1" --timeout 10
hosted_by chat

# The terminal takes it over, and a prompt sent the moment the composer is handed back starts a chat host.
scripts/ui click 'text=Terminal'
scripts/ui wait 'text=This session is live in chat in this window.' --timeout 5
scripts/ui click 'text=Open here instead'
scripts/ui until "$(terminal_shows "\"fake-claude terminal: session $sid\"")" --timeout 10
hosted_by terminal
scripts/ui click 'text=Manager'
scripts/ui wait 'text=Chat here instead' --timeout 5
scripts/ui click 'text=Chat here instead'
scripts/ui wait "$box" --timeout 8
send 'straight back'
scripts/ui until "$(settled '"Echo: straight back"') >= 1" --timeout 10
[[ "$(scripts/ui js 'document.body.innerText.includes("still closing")')" == false ]]
hosted_by chat

# Deleting it stops its chat host first and leaves no claude behind.
running
scripts/ui click --right "$(row "$sid")"
scripts/ui click 'text=Delete'
scripts/ui click 'text=Confirm delete'
scripts/ui wait "$(row "$sid")" --gone --timeout 10
expect_exit 1 running
[[ -z "$(find "$PROOF_SANDBOX/projects" -name "$sid.jsonl")" ]]
