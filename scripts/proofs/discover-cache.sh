#!/usr/bin/env bash
# Proof: a restart lists sessions from the copy's own discovery cache file without reparsing them, and a session file that changes after it was cached is read again.
# fixture: scripts/fork-fixture.sh
set -euo pipefail

D_ID=$(python3 -I -c 'import uuid; print(uuid.uuid5(uuid.UUID("6f6b5e2a-8a51-4a4e-9a7e-0f0f0f0f0f0f"), "session-D"))')
D="[data-session-id=\"$D_ID\"]"
db="$(scripts/agent-app.sh paths | sed -n 's/^cache=//p')/discover-cache.db"
on_sandbox=(--sandbox "$PROOF_SANDBOX" --agy-sandbox "$PROOF_AGY_SANDBOX" --agy-home "$PROOF_AGY_HOME")
row_has() { printf "(document.querySelector('%s')?.innerText ?? '').includes('%s')" "$1" "$2"; }

scripts/ui focus
scripts/ui wait "$D" --timeout 10
scripts/ui until "$(row_has "$D" 'D: what about caching the build outputs?')" --timeout 5
[[ -s "$db" ]]

# A title only the cache holds shows after a restart only when the row came from the cache, not the file.
scripts/agent-app.sh stop >/dev/null
[[ "$(python3 -I - "$db" "$D_ID.jsonl" <<'PY'
import sqlite3, sys
c = sqlite3.connect(sys.argv[1])
n = c.execute("update claude_files set title = 'Title kept in the cache' where path like '%/' || ?", (sys.argv[2],)).rowcount
c.commit()
print(n)
PY
)" == 1 ]]
scripts/agent-app.sh start --keep-state "${on_sandbox[@]}" >/dev/null
scripts/ui focus
scripts/ui wait "$D" --timeout 10
scripts/ui until "$(row_has "$D" 'Title kept in the cache')" --timeout 5

# A new mtime on the file is a miss: the next poll reads it again and the planted title goes.
touch "$(find "$PROOF_SANDBOX/projects" -name "$D_ID.jsonl")"
scripts/ui until "!$(row_has "$D" 'Title kept in the cache') && $(row_has "$D" 'D: what about caching the build outputs?')" --timeout 8
