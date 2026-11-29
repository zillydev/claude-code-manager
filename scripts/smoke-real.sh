#!/usr/bin/env bash
# scripts/smoke-real.sh [claude] [agy] (both by default; `make smoke-real`): the installed claude and agy in the hidden
# agent copy, each on its lane (scripts/real-claude.sh, scripts/real-agy.sh), never the user's ~/.claude or
# ~/.gemini. Runs scripts/smoke/<cli>.sh on a fresh copy per CLI, then checks every CLI it started has ended. It
# spends real model turns, so it runs on demand, never from `make test` or `make proofs`.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
cd "$ROOT"
OUT="$ROOT/screenshots/smoke-real"
STATE="$(scripts/agent-app.sh paths | sed -n 's/^state=//p')"

say() { printf '\033[1;34m[smoke-real]\033[0m %s\n' "$*" >&2; }

clis=("$@")
if [[ ${#clis[@]} -eq 0 ]]; then clis=(claude agy); fi
for cli in "${clis[@]}"; do
  [[ "$cli" == claude || "$cli" == agy ]] || { echo "usage: $0 [claude] [agy]" >&2; exit 3; }
done

# Both lanes signed in before either spends a turn.
for cli in "${clis[@]}"; do
  if ! "scripts/real-$cli.sh" status | grep -qx 'login=yes'; then
    if [[ "$cli" == claude ]]; then
      say "the claude lane is not logged in; log it in once: CLAUDE_CONFIG_DIR=$(scripts/real-claude.sh path) claude auth login"
    else
      say "the agy lane is not signed in; sign it in once, in your own terminal: $ROOT/scripts/real-agy.sh login"
    fi
    exit 2
  fi
done

rm -rf "$OUT"
mkdir -p "$OUT"
: >"$OUT/pids"
: >"$OUT/sessions"

# A CLI the copy started that outlived it: its pid alive with the start time recorded, or any process still naming
# one of the smoke's sessions.
leaks() {
  python3 -I - "$OUT/pids" "$OUT/sessions" <<'PY'
import subprocess, sys
pids = [l.rstrip("\n").split("\t") for l in open(sys.argv[1]) if l.strip()]
sessions = [l.strip() for l in open(sys.argv[2]) if l.strip()]
live = {}
for line in subprocess.run(["ps", "-axo", "pid=,lstart=,command="], capture_output=True, text=True).stdout.splitlines():
    f = line.split(None, 6)
    live[f[0]] = (" ".join(f[1:6]), f[6] if len(f) > 6 else "")
found = {pid: cmd for pid, since, cmd in pids if pid in live and live[pid][0] == since}
for pid, (_, cmd) in live.items():
    exe = cmd.split()[0].rsplit("/", 1)[-1] if cmd else ""
    if exe in ("claude", "antigravity", "agy") and any(s in cmd for s in sessions):
        found[pid] = cmd
for pid, cmd in sorted(found.items()):
    print(pid, cmd[:160], sep="\t")
PY
}

finish() {
  local rc=$? left
  scripts/agent-app.sh stop >/dev/null 2>&1 || true
  scripts/real-claude.sh release >/dev/null 2>&1 || true
  scripts/real-agy.sh release >/dev/null 2>&1 || true
  left="$(leaks)"
  if [[ -n "$left" ]]; then
    say "CLI processes outlived the copy (killed now):"
    printf '%s\n' "$left" >&2
    cut -f1 <<<"$left" | xargs kill 2>/dev/null || true
    rc=1
  fi
  if [[ $rc == 0 ]]; then say "PASS ${clis[*]}  screenshots: $OUT"; else say "FAIL (exit $rc)  screenshots and log: $OUT"; fi
  exit $rc
}
trap finish EXIT

# ccm for the walks' checks, built before any turn is spent.
cargo build -q -p claude-code-manager-cli --bin ccm

for cli in "${clis[@]}"; do
  if [[ "$cli" == claude ]]; then
    say "claude $(claude --version 2>/dev/null | head -1)"
    scripts/real-claude.sh reset
    scripts/agent-app.sh restart --real-claude
  else
    say "agy $(agy --version 2>/dev/null | head -1)"
    scripts/real-agy.sh reset
    scripts/agent-app.sh restart --real-agy
  fi
  scripts/ui logs --clear >/dev/null
  # A failed walk leaves its last screen and terminal text, before the EXIT trap stops the copy.
  if ! SMOKE_OUT="$OUT" SMOKE_STATE="$STATE" bash -c 'set -E; trap '\''echo "smoke: line $LINENO failed: $BASH_COMMAND" >&2'\'' ERR; source "$1"' smoke "scripts/smoke/$cli.sh" 2>&1 |
    tee "$OUT/$cli.log"; then
    cp "$(scripts/ui snap --width 1000 | cut -d' ' -f1)" "$OUT/$cli-failed.png" 2>/dev/null || true
    scripts/ui js '[...document.querySelectorAll(".xterm-rows")].filter((r) => r.offsetParent).map((r) => r.innerText).join("\n")' \
      >"$OUT/$cli-failed-terminal.txt" 2>&1 || true
    exit 1
  fi
  errors="$(scripts/ui logs 2>&1 || true)"
  if [[ "$errors" != "(no console errors or warnings)" ]]; then
    say "console errors in the $cli walk:"
    printf '%s\n' "$errors" | tee -a "$OUT/$cli.log" >&2
    exit 1
  fi
  scripts/agent-app.sh stop
done
