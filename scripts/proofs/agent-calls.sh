#!/usr/bin/env bash
# Proof: Agent, SendMessage, Workflow, Skill and task calls read as prose, chips and one-line receipts instead of JSON, names resolved from the session; task notices show a status pill and a markdown report; find lands inside each.
# fixture: scripts/agent-fixture.sh
set -euo pipefail

sid=$(python3 -I -c 'import uuid; print(uuid.uuid5(uuid.UUID("8d2c4b6a-1e3f-4a5b-9c7d-2a2a2a2a2a2a"), "session"))')
scripts/ui focus
scripts/ui click "[data-session-id=\"$sid\"]"
scripts/ui wait 'text=All four are accounted for.' --timeout 10

row() { scripts/ui js "[...document.querySelectorAll('button')].find((b) => b.innerText.includes('$1')).innerText.replace(/\s+/g, ' ').trim()"; }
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
# The same inside a collapsed task report, whose `&lt;sandbox&gt;` arrived escaped.
scripts/ui key cmd+a
scripts/ui type 'under <sandbox>/chat-work'
scripts/ui until "[...(CSS.highlights.get('cm-find-active') ?? [])][0]?.toString() === 'under <sandbox>/chat-work'" --timeout 5
# A message's summary and an Agent's description live only in the row, and find still reaches them.
for q in 'Protocol fixes from the review' 'Check spec coverage' 'Review the diff for bugs' 'Port the protocol'; do
  scripts/ui key cmd+a
  scripts/ui type "$q"
  scripts/ui until "[...(CSS.highlights.get('cm-find-active') ?? [])][0]?.toString() === '$q'" --timeout 5
done
scripts/ui key Escape

scripts/ui click 'text=Build chat protocol translator'
input='document.querySelector("[data-seg-id$=\":tool-input\"]")'
[[ "$(scripts/ui js "$input.querySelector('strong')?.innerText")" == 'Read first:' ]]
[[ "$(scripts/ui js "$input.querySelectorAll('li').length")" == 2 ]]
[[ "$(scripts/ui js "/\\\\n|\\\\\"/.test($input.innerText)")" == false ]]
scripts/ui wait 'text=launched in background · agent ad468b47ac7267773' --timeout 5
[[ "$(scripts/ui js "document.body.innerText.includes('internal metadata')")" == false ]]

# A foreground agent's report renders as markdown; a failed launch keeps its raw error.
scripts/ui click 'text=Check spec coverage'
scripts/ui wait 'h2' --timeout 5
[[ "$(scripts/ui js "[...document.querySelectorAll('[data-seg-id\$=\":tool-result\"] h2')].map((h) => h.innerText).join()")" == 'Coverage' ]]
scripts/ui click 'text=Review the diff'
scripts/ui wait "text=Agent type 'reviewer' not found. Available agents: general-purpose, Explore" --timeout 5

# A message names the agent it went to, reads as markdown, and its receipt is one line.
[[ "$(row 'Protocol fixes from the review')" == '▸ SendMessage: Protocol fixes from the review → Build chat protocol translator' ]]
scripts/ui click 'text=Protocol fixes from the review'
scripts/ui wait 'text=Resuming agent ad468b4' --timeout 5
[[ "$(scripts/ui js "document.body.innerText.includes('resumedAgentId')")" == false ]]
[[ "$(scripts/ui js "[...document.querySelectorAll('[data-seg-id\$=\":tool-input\"] strong')].some((e) => e.innerText === 'Protocol')")" == true ]]

# A task notice leads with its status; an escaped summary reads as typed.
[[ "$(scripts/ui js "[...document.querySelectorAll('[data-task-status]')].map((e) => e.dataset.taskStatus).join()")" == completed,killed,completed,completed ]]
scripts/ui wait 'text=Background command "cd chat && cargo test" was stopped' --timeout 5
# A notice delivered mid-turn exists only as a queued attachment, and shows like the others.
scripts/ui wait 'text=Agent "Build fake claude harness" finished' --timeout 5

# A workflow is named by its script's meta, its script and args highlighted, and its launch notice one line.
[[ "$(row 'review-changes')" == '▸ Workflow: review-changes · Review changed files across dimensions' ]]
[[ "$(row 'session-digest')" == '▸ Workflow: session-digest' ]]
scripts/ui click 'text=session-digest'
scripts/ui wait 'text=launched in background · run wf_32b5841a-2b3 · Answer a question about a long session' --timeout 5
[[ "$(scripts/ui js "document.body.innerText.includes('Transcript dir')")" == false ]]
[[ "$(scripts/ui js "!!document.querySelector('[data-seg-id\$=\":tool-input\"] code.language-json .hljs-attr')")" == true ]]

# A workflow's report is its JSON return value, cut off by Claude Code: it reads as the prose inside, with a note.
scripts/ui click 'text=Dynamic workflow "review-changes" completed'
scripts/ui wait 'text=… 118018 more characters in /tmp/tasks/wsj6l0ewo.output' --timeout 5
[[ "$(scripts/ui js "[...document.querySelectorAll('[data-seg-id\$=\":task-result\"] h2')].map((h) => h.innerText).join()")" == 'Chunk 1' ]]
[[ "$(scripts/ui js "document.body.innerText.includes('{\"answer\"')")" == false ]]

# A skill shows its args as markdown and its launch as one word; tasks read by number and subject with a status pill;
# output and stop calls name what they read or stopped, from the launch that started it.
rows() { scripts/ui js "[...document.querySelectorAll('button')].map((b) => b.innerText.replace(/\s+/g, ' ').trim()).filter((t) => /^▸ (Skill|Task\w+):/.test(t)).join(' | ')"; }
[[ "$(rows)" == '▸ Skill: kb · search for **DNS** activation | ▸ TaskList: all tasks | ▸ TaskCreate: Port the protocol #1 | ▸ TaskUpdate: #1 Port the protocol in progress | ▸ TaskUpdate: #1 Port the protocol blocked by #2 | ▸ TaskGet: #1 Port the protocol | ▸ TaskOutput: Watch the chat log running b28f2owu2 | ▸ TaskStop: Watch the chat log b28f2owu2' ]]
[[ "$(scripts/ui js "document.querySelector('[data-todo-status]').dataset.todoStatus")" == in_progress ]]
scripts/ui click 'text=kb · search for **DNS** activation'
scripts/ui wait 'text=launched' --timeout 5
scripts/ui click 'text=TaskStop:'
scripts/ui wait 'text=stopped' --timeout 5
[[ "$(scripts/ui js "document.body.innerText.includes('Successfully stopped')")" == false ]]
scripts/ui click 'text=TaskOutput:'
scripts/ui wait 'text=Waits up to 30s for task b28f2owu2' --timeout 5
[[ "$(scripts/ui js "document.body.innerText.includes('shell command · running · stopped waiting')")" == true ]]
[[ "$(scripts/ui js "document.body.innerText.includes('<retrieval_status>')")" == false ]]
