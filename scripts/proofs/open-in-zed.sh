#!/usr/bin/env bash
# Proof: the project filter's Zed button opens exactly the filtered folder, shows only when the filter names one folder, and says so when that folder is gone.
# fixture: scripts/projects-fixture.sh
set -euo pipefail

zed='[aria-label="Open in Zed"]'
pick() { scripts/ui click '[title="Filter by project"]'; scripts/ui click "$1"; }
# The chip, its Zed button and the rest of the filters stay on one line.
one_line() { scripts/ui until "(() => { const row = document.querySelector('$zed').parentElement.parentElement; return new Set([...row.children].map((c) => Math.round(c.getBoundingClientRect().top / 10))).size === 1 })()" --timeout 5; }

scripts/ui focus
scripts/ui wait 'text=All projects' --timeout 10
[[ "$(scripts/ui eval "!!document.querySelector('$zed')")" == false ]]

# Two folders named app: the filter picks one by path, and the button opens that one.
pick '[title$="/work/b/app"]'
scripts/ui wait "$zed" --timeout 5
one_line
scripts/ui click "$zed"
scripts/ui effects --wait "$PROOF_SANDBOX/work/b/app"
[[ "$(scripts/ui effects)" != *"/work/a/app"* ]]

pick 'text=solo'
scripts/ui click "$zed"
scripts/ui effects --wait "$PROOF_SANDBOX/work/solo"

pick 'text=gone'
scripts/ui click "$zed"
scripts/ui wait 'text=no longer exists' --timeout 5
[[ "$(scripts/ui effects)" != *"/work/gone"* ]]

pick 'text=All projects'
scripts/ui wait "$zed" --gone --timeout 5
scripts/ui wait '[role=alert]' --gone --timeout 5
