#!/usr/bin/env bash
# Proof: an Agent call shows how it runs as chips (with the effort its subagent recorded), its prompt and report as markdown, a background launch as one line, and find lands inside a collapsed prompt.
# fixture: scripts/agent-fixture.sh
set -euo pipefail

sid=$(python3 -I -c 'import uuid; print(uuid.uuid5(uuid.UUID("8d2c4b6a-1e3f-4a5b-9c7d-2a2a2a2a2a2a"), "session"))')
scripts/ui focus
scripts/ui click "[data-session-id=\"$sid\"]"
scripts/ui wait 'text=All four are accounted for.' --timeout 10

row() { scripts/ui eval "[...document.querySelectorAll('button')].find((b) => b.innerText.includes('$1')).innerText.replace(/\s+/g, ' ').trim()"; }
scripts/ui wait "text=medium" --timeout 5
[[ "$(row 'Build chat protocol translator')" == '▸ Agent: Build chat protocol translator general-purpose opus medium background' ]]
[[ "$(row 'Build fake claude harness')" == '▸ Agent: Build fake claude harness general-purpose sonnet worktree background' ]]
[[ "$(row 'Check spec coverage')" == '▸ Agent: Check spec coverage Explore low' ]]

# Find reaches into a collapsed prompt, across inline code, and paints exactly the query.
scripts/ui key cmd+f
scripts/ui click 'button[title^="Include tool calls"]'
scripts/ui click 'input[placeholder="Find in session"]'
scripts/ui type 'fake claude binary'
scripts/ui until "[...(CSS.highlights.get('cm-find-active') ?? [])][0]?.toString() === 'fake claude binary'" --timeout 5
scripts/ui key Escape

scripts/ui click 'text=Build chat protocol translator'
input='document.querySelector("[data-seg-id$=\":tool-input\"]")'
[[ "$(scripts/ui eval "$input.querySelector('strong')?.innerText")" == 'Read first:' ]]
[[ "$(scripts/ui eval "$input.querySelectorAll('li').length")" == 2 ]]
[[ "$(scripts/ui eval "/\\\\n|\\\\\"/.test($input.innerText)")" == false ]]
scripts/ui wait 'text=launched in background · agent ad468b47ac7267773' --timeout 5
[[ "$(scripts/ui eval "document.body.innerText.includes('internal metadata')")" == false ]]

# A foreground agent's report renders as markdown; a failed launch keeps its raw error.
scripts/ui click 'text=Check spec coverage'
scripts/ui wait 'h2' --timeout 5
[[ "$(scripts/ui eval "[...document.querySelectorAll('[data-seg-id\$=\":tool-result\"] h2')].map((h) => h.innerText).join()")" == 'Coverage' ]]
scripts/ui click 'text=Review the diff'
scripts/ui wait "text=Agent type 'reviewer' not found. Available agents: general-purpose, Explore" --timeout 5
