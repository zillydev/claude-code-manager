# Sourced by scripts/smoke/*.sh, which scripts/smoke-real.sh runs on a lane copy with SMOKE_OUT (screenshots, the
# CLI processes seen) and SMOKE_STATE (the copy's state dir) set.

say() { printf '\033[1;32m[smoke]\033[0m %s\n' "$*" >&2; }

row() { printf '[data-session-id="%s"]' "$1"; }
msg() { printf '[data-msg-uuids~="%s"]' "$1"; }
selected() { scripts/ui until "document.querySelector('$(row "$1")')?.className.includes('border-l-[var(--color-accent)]')" --timeout 10 >/dev/null; }
# The visible terminal's text, as a page expression.
TERM_TEXT='[...document.querySelectorAll(".xterm-rows")].filter((r) => r.offsetParent).map((r) => r.innerText).join("\n")'
term_until() { scripts/ui until "$1" --timeout "${2:-30}" >/dev/null; }
shown_terminal() { scripts/ui js "$TERM_TEXT"; }
XTERM_SHOWN='[...document.querySelectorAll(".xterm")].some((x) => x.offsetParent)'
# ⌘E toggles between the transcript and the Terminal tab: these go to one of them from either.
show_terminal() {
  if [[ "$(scripts/ui js "$XTERM_SHOWN")" != true ]]; then scripts/ui key cmd+e >/dev/null; fi
  scripts/ui until "$XTERM_SHOWN" --timeout 10 >/dev/null
}
show_manager() {
  if [[ "$(scripts/ui js "$XTERM_SHOWN")" == true ]]; then scripts/ui key cmd+e >/dev/null; fi
  scripts/ui until "!($XTERM_SHOWN)" --timeout 10 >/dev/null
}

prompt() {
  scripts/ui click '.xterm-screen' >/dev/null
  scripts/ui type "$1" >/dev/null
  scripts/ui key Enter >/dev/null
}

shot() { cp "$(scripts/ui snap --width 1000 | cut -d' ' -f1)" "$SMOKE_OUT/$1.png"; }

# A sentinel no other session holds: letters first, so it reads as one word to the search.
sentinel() { printf 'smk%s%s' "$1" "$(openssl rand -hex 4)"; }

# The app's descendants running a CLI, as "pid lstart command" lines appended to $SMOKE_OUT/pids, so the runner can
# check after the copy stops that each one ended with it.
track_pids() {
  python3 -I - "$(cat "$SMOKE_STATE/app.pid")" >>"$SMOKE_OUT/pids" <<'PY'
import subprocess, sys
app = int(sys.argv[1])
rows = {}
for line in subprocess.run(["ps", "-axo", "pid=,ppid=,lstart=,command="], capture_output=True, text=True).stdout.splitlines():
    f = line.split(None, 7)
    rows[int(f[0])] = (int(f[1]), " ".join(f[2:7]), f[7] if len(f) > 7 else "")
kids, stack = [], [app]
while stack:
    p = stack.pop()
    found = [pid for pid, r in rows.items() if r[0] == p]
    kids += found
    stack += found
for pid in kids:
    cmd = rows[pid][2]
    exe = cmd.split()[0].rsplit("/", 1)[-1] if cmd else ""
    if exe in ("claude", "antigravity", "agy"):
        print(pid, rows[pid][1], cmd, sep="\t")
PY
}

# Whether a process the app started for session $1 (its id in the command line) is running.
cli_for() {
  local pid
  pid="$(cat "$SMOKE_STATE/app.pid")"
  track_pids
  python3 -I - "$pid" "$1" <<'PY'
import subprocess, sys
app, sid = int(sys.argv[1]), sys.argv[2]
rows = {}
for line in subprocess.run(["ps", "-axo", "pid=,ppid=,command="], capture_output=True, text=True).stdout.splitlines():
    f = line.split(None, 2)
    rows[int(f[0])] = (int(f[1]), f[2] if len(f) > 2 else "")
def under(p):
    while p in rows and p != 1:
        if p == app:
            return True
        p = rows[p][0]
    return False
sys.exit(0 if any(sid in c and under(p) for p, (_, c) in rows.items()) else 1)
PY
}

# Waits up to $2 seconds (default 15) for the CLI of session $1 to end, the way a closed tab should leave it.
cli_gone() {
  local i
  for i in $(seq $((${2:-15} * 4))); do
    cli_for "$1" || return 0
    sleep 0.25
  done
  say "the CLI for $1 is still running after its terminal closed"
  return 1
}

close_terminal() {
  scripts/ui js "document.querySelector('button[title^=\"Close terminal session\"]').click(), 1" >/dev/null
}

search_all() {
  scripts/ui key cmd+3 >/dev/null
  scripts/ui click 'input[placeholder="Search all sessions…"]' >/dev/null
  scripts/ui key cmd+a >/dev/null
  scripts/ui type "$1" >/dev/null
  scripts/ui key Enter >/dev/null
  scripts/ui until '/^\d+ results?$/m.test(document.body.innerText)' --timeout 20 >/dev/null
}

# Clicks, for real, the global find hit of role $1 (user or assistant) holding $2.
click_hit() {
  scripts/ui until "(() => {
    const hit = [...document.querySelectorAll('button, [role=button]')].find((b) => b.innerText.includes('$2') && b.innerText.trim().startsWith('$1'));
    if (hit) hit.setAttribute('data-smoke-hit', '1');
    return !!hit;
  })()" --timeout 10 >/dev/null
  scripts/ui click '[data-smoke-hit]' >/dev/null
}

# The message is on screen and holds the find bar's active match.
landed() {
  scripts/ui until "(() => {
    const el = document.querySelector('$(msg "$1")');
    const hit = CSS.highlights.get('cm-find-active');
    if (!el || !hit || hit.size !== 1) return false;
    const r = el.getBoundingClientRect();
    return r.top >= 0 && r.bottom <= innerHeight && el.contains([...hit][0].commonAncestorContainer);
  })()" --timeout 15 >/dev/null
}

# A message's ⋯ menu: Fork from here.
fork_from() {
  scripts/ui js "document.querySelector('$(msg "$1") button[title=\"Message actions\"]').click(), 1" >/dev/null
  scripts/ui wait 'text=Fork from here' --timeout 5 >/dev/null
  scripts/ui click 'text=Fork from here' >/dev/null
}
