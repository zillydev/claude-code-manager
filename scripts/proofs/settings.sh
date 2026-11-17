#!/usr/bin/env bash
# Proof: Settings opens and closes repeatedly, from the gear and with Escape, without a console error (prove fails on any).
set -euo pipefail

scripts/ui focus
for _ in 1 2 3; do
  scripts/ui click 'button[title^="Settings"]'
  scripts/ui wait 'text=Default project on launch' --timeout 5
  scripts/ui key Escape
  scripts/ui wait 'text=Default project on launch' --gone --timeout 5
done
scripts/ui click 'button[title^="Settings"]'
scripts/ui wait 'text=Default project on launch' --timeout 5
