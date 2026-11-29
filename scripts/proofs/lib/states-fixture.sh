#!/usr/bin/env bash
# The Claude sandbox every registry state needs (scripts/chat-states.sh): a `# fixture:` line names one command.
set -euo pipefail
usage="usage: $0 CLAUDE_CONFIG_DIR: writes the sessions every scripts/chat-states.sh state needs (chat-states-fixture.sh, long-fixture.sh)"
if [[ "${1:-}" == -h || "${1:-}" == --help ]]; then echo "$usage"; exit 0; fi
[[ $# -eq 1 ]] || { echo "$usage" >&2; exit 1; }
here="$(cd "$(dirname "$0")/../.." && pwd -P)"
for f in chat-states-fixture.sh long-fixture.sh; do
  [[ -x "$here/$f" ]] || { echo "states-fixture: needs scripts/$f (the stand-in owner's)" >&2; exit 2; }
  "$here/$f" "$1"
done
# The user's showThinkingSummaries, as theirs is on: the stand-in streams a reply's thinking summary once ccm asks for it.
mkdir -p "$1/fake-claude"
: >"$1/fake-claude/summaries"
