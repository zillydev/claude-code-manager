#!/usr/bin/env bash
# Proof: Settings opens and closes repeatedly without a console error, its skip-permissions toggle is saved for new sessions, the saved sidebar width yields to a small window's session pane, and text reads (scripts/ui check contrast) in the dark and light themes, Settings and a session's Details included.
# fixture: scripts/status-fixture.sh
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
[[ "$(scripts/ui js --body "return $saved")" == false ]]
scripts/ui click 'text=Skip even protected permission prompts'
scripts/ui until "$saved" --timeout 5
scripts/ui key Escape
scripts/ui wait 'text=Default project on launch' --gone --timeout 5

# The saved width stays 600 while a small window caps what it shows; a drag there starts from what it shows.
width='(await window.__TAURI__.core.invoke("get_config")).ui.sidebarWidth'
handle='Math.round(document.querySelector(".cursor-col-resize").getBoundingClientRect().x)'
pane='document.querySelector("main").getBoundingClientRect().width'
scripts/ui resize 1400 900
x="$(scripts/ui js "$handle")"
scripts/ui drag "$((x + 1)),400" "$((x + 700)),400" --steps 6
scripts/ui until "$width === 600" --timeout 5
scripts/ui resize 700 600
scripts/ui until "$handle === 300 && $pane >= 396" --timeout 5
[[ "$(scripts/ui js --body "return $width")" == 600 ]]
# A drag to the small window's cap keeps the wider saved width.
scripts/ui drag 301,400 361,400 --steps 4
scripts/ui resize 1400 900
scripts/ui until "$handle === 600 && $width === 600" --timeout 5
scripts/ui resize 700 600
scripts/ui until "$handle === 300" --timeout 5
scripts/ui drag 301,400 251,400 --steps 4
scripts/ui until "$width === 250" --timeout 5
scripts/ui resize 1400 900
scripts/ui until "$handle === 250" --timeout 5

# Every text against what is drawn under it, in each theme: the sidebar, a transcript with Details, and Settings.
bg='getComputedStyle(document.documentElement).getPropertyValue("--color-bg").trim()'
row="[data-session-id=\"$(scripts/status-fixture.sh "$PROOF_SANDBOX" id reply)\"]"
scripts/ui click "$row"
scripts/ui wait '[data-seg-id]' --timeout 10
scripts/ui click '[data-details-toggle]'
scripts/ui wait '[data-details-popover]' --timeout 5
for theme in Light 'GitHub Dark'; do
  scripts/ui check contrast
  scripts/ui click 'button[title^="Settings"]'
  scripts/ui wait 'text=Default project on launch' --timeout 5
  scripts/ui click "text=$theme"
  [[ "$theme" == Light ]] && want='#ffffff' || want='#0d1117'
  scripts/ui until "$bg === '$want'" --timeout 5
  scripts/ui check contrast
  scripts/ui key Escape
  scripts/ui wait 'text=Default project on launch' --gone --timeout 5
done
scripts/ui check contrast
