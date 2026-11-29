#!/usr/bin/env bash
# Proof: a row's Tags… editor adds a tag to the row and its × takes it off again, a long tag's chips truncating inside the editor.
# fixture: scripts/fork-fixture.sh
set -euo pipefail

uid() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID("6f6b5e2a-8a51-4a4e-9a7e-0f0f0f0f0f0f"), sys.argv[1]))' "$1"; }
ROW="[data-session-id=\"$(uid session-B)\"]"
TAG=project-phoenix-q4-migration-followups-for-the-billing-and-auth-services
right() { printf "document.querySelector('%s').getBoundingClientRect().right" "$1"; }
# The Tags… editor's input spans its full width.
INPUT="input[placeholder^=\"Add a tag\"]"
on_row() { printf "document.querySelector('%s').textContent.includes('%s') === %s" "$ROW" "$TAG" "$1"; }

scripts/ui focus
scripts/ui wait "$ROW" --timeout 10
scripts/ui click --right "$ROW"
scripts/ui click 'text=Tags…'
scripts/ui wait "$INPUT" --timeout 5
scripts/ui type "$TAG"
scripts/ui key Enter
scripts/ui until "$(on_row true)" --timeout 5

# A real click on the ×: one drawn past its chip's clipped edge lands on the backdrop and closes the editor instead.
scripts/ui click "[title=\"Remove tag $TAG\"]"
scripts/ui wait 'text=No tags yet' --timeout 5
scripts/ui until "$(on_row false)" --timeout 5

# The tag is now a suggestion, whose chip stays within the editor's width.
scripts/ui wait 'button[title="Add this tag"]' --timeout 5
scripts/ui until "$(right 'button[title=\"Add this tag\"] > span') <= $(right "$INPUT") + 0.5" --timeout 5
