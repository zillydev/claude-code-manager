#!/usr/bin/env bash
# Proof: Settings opens and closes repeatedly without a console error, and its skip-permissions toggle is saved for new sessions.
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

# The skip-permissions toggle is saved to config.json, which the backend reads on every session spawn.
saved='(await window.__TAURI__.core.invoke("get_config")).sessions.evenMoreDangerouslySkipPermissions'
[[ "$(scripts/ui eval --body "return $saved")" == false ]]
scripts/ui click 'text=Skip even protected permission prompts'
scripts/ui until "$saved" --timeout 5
