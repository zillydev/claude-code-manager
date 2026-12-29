# client/scripts/live-signins.sh: sourced by every live runner (client/scripts/live-tests.sh, scripts/orch-live.sh), which
# defines `say` and `$CLIENT` first. `live_signins` drops every inherited variable that could sign a CLI in another way
# or point it at another store, needs claude and agy on PATH, exports the Claude token (~/.claude-code-oauth-token as
# CLAUDE_CODE_OAUTH_TOKEN) and the signed-in agy home's .gemini (CCM_LIVE_AGY_AUTH), and sets TMPDIR to this user's own
# temp dir, exiting 2 naming the one-time sign-in when either is missing or when that temp dir lies in the user's own
# folders. Of the inherited CCM_LIVE_* only CCM_LIVE_OPENCODE_KEY stays, a key of OpenCode's own vendor for the one test
# that asks a real model through it; its others need no sign-in and look for `opencode` themselves, as ccm does.
# `live_run NAME` makes the run's folder $RUN, which the tests get as CCM_LIVE_RUN and keep their sandboxes in, and gives
# them a shell that reads none of the user's files. `live_versions` prints each other CLI's version, asked in $RUN, and
# hands down a copy of ~/.codex/auth.json in $RUN with an empty refresh token (CCM_LIVE_CODEX_AUTH), or says why the Codex
# tests skip. `live_settle TRIES WAIT_S` fails when a process outlives the tests, and ends those that nothing else would.

live_signins() {
  # Nothing inherited may sign a CLI in another way or point it at another store: the sandboxes' own sign-ins only.
  for v in $(compgen -e); do
    if [[ "$v" == CCM_LIVE_OPENCODE_KEY ]]; then continue; fi
    if [[ "$v" =~ ^(AGY_|GEMINI_|ANTIGRAVITY_|CLAUDE|CCM_AGY_|CCM_LIVE_|ANTHROPIC_|GOOGLE_|CODEX_|OPENAI_|OPENCODE|CCM_OPENCODE_) ]]; then
      unset "$v"
    fi
  done

  for cli in claude agy; do
    command -v "$cli" >/dev/null || { say "no $cli on PATH"; exit 1; }
  done
  TOKEN_FILE="$HOME/.claude-code-oauth-token"
  AGY_AUTH="${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager/agents/agy-home/.gemini"
  if [[ ! -s "$TOKEN_FILE" ]]; then
    say "no Claude sign-in in $TOKEN_FILE; make one once, in your own terminal: claude setup-token, then save the token there (chmod 600)"
    exit 2
  fi
  if [[ ! -s "$AGY_AUTH/antigravity-cli/antigravity-oauth-token" ]]; then
    say "agy is not signed in under ${AGY_AUTH%/.gemini}; sign it in once, in your own terminal: $(cd "$CLIENT/.." && pwd -P)/scripts/real-agy.sh login"
    exit 2
  fi
  CLAUDE_CODE_OAUTH_TOKEN="$(tr -d '[:space:]' <"$TOKEN_FILE")"
  export CLAUDE_CODE_OAUTH_TOKEN CCM_LIVE_AGY_AUTH="$AGY_AUTH" AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1

  # Every test writes under the temp dir before ccm-app's guard runs, so an inherited TMPDIR never chooses it.
  TMPDIR="$(getconf DARWIN_USER_TEMP_DIR 2>/dev/null || true)"
  TMPDIR="$(cd "${TMPDIR:-/tmp}" && pwd -P)"
  export TMPDIR
  for own in "$HOME/Library" "$HOME/.claude" "$HOME/.gemini" "$HOME/.codex" "${XDG_CONFIG_HOME:-$HOME/.config}/claude-code-manager"; do
    own="$( (cd "$own" 2>/dev/null && pwd -P) || printf '%s' "$own")"
    if [[ "$TMPDIR/" == "$own/"* ]]; then
      say "the temp dir $TMPDIR is under $own, the user's own"
      exit 2
    fi
  done
}

# Dropping a variable is not enough: ccm starts OpenCode's service with what an interactive shell exports, and that would
# read the user's own files.
live_run() {
  RUN="$(mktemp -d "$TMPDIR/$1.XXXXXX")"
  mkdir "$RUN/groups" "$RUN/sessions" "$RUN/shell"
  export CCM_LIVE_RUN="$RUN" SHELL=/bin/zsh ZDOTDIR="$RUN/shell"
}

live_versions() {
  # Asked in the run folder, so not even a version check reads or writes the user's ~/.claude or ~/.gemini.
  mkdir -p "$RUN/version"
  say "claude $(cd "$RUN/version" && CLAUDE_CONFIG_DIR="$RUN/version" claude --version 2>/dev/null | head -1)"
  say "agy $(cd "$RUN/version" && HOME="$RUN/version" AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1 agy --version 2>/dev/null | head -1)"
  # Codex's sign-in, copied with its refresh token emptied, so no sandbox can rotate (and so sign out) the user's own.
  CODEX_AUTH="$HOME/.codex/auth.json"
  if ! command -v codex >/dev/null; then
    say "codex: none on PATH; the Codex tests skip"
  elif [[ ! -s "$CODEX_AUTH" ]]; then
    say "codex: no sign-in in $CODEX_AUTH; the Codex tests skip (sign in once, in your own terminal: codex login)"
  else
    say "codex $(cd "$RUN/version" && CODEX_HOME="$RUN/version" codex --version 2>/dev/null | head -1)"
    (umask 077 && python3 -I -c 'import datetime, json, sys
auth = json.load(open(sys.argv[1]))
auth.setdefault("tokens", {})["refresh_token"] = ""
auth["last_refresh"] = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ")
open(sys.argv[2], "w").write(json.dumps(auth))' "$CODEX_AUTH" "$RUN/codex-auth.json")
    export CCM_LIVE_CODEX_AUTH="$RUN/codex-auth.json"
  fi
}

# Every process group the tests recorded that still has a member, every process naming a session they recorded (one file
# per record, ccm-core/tests/shared/live_sandbox.rs `record`, so parallel tests never interleave), and every process with a
# file of the run open, as OpenCode's service, which leads a group of its own.
live_leaks() {
  local pgid id
  while read -r pgid; do
    if [[ -n "$pgid" ]] && kill -0 -- "-$pgid" 2>/dev/null; then echo "group $pgid: $(pgrep -g "$pgid" | tr '\n' ' ')"; fi
  done < <(cat "$RUN"/groups/* 2>/dev/null)
  while read -r id; do
    [[ -n "$id" ]] && pgrep -lf "$id" || true
  done < <(cat "$RUN"/sessions/* 2>/dev/null)
  live_holders
}

# `<pid> <command line>` of every process with a file under $RUN open, or its working folder there.
live_holders() {
  local pids
  pids="$(lsof -nP -t +D "$RUN" 2>/dev/null | tr '\n' ',')" || true
  [[ -z "$pids" ]] || ps -o pid=,command= -p "${pids%,}" || true
}

# What of the tests' still runs after up to TRIES times WAIT_S seconds.
live_left() {
  local tries="$1" left
  while left="$(live_leaks)" && [[ -n "$left" && $tries -gt 0 ]]; do
    sleep "$2"
    tries=$((tries - 1))
  done
  printf '%s' "$left"
}

live_settle() {
  local left
  left="$(live_left "$@")"
  [[ -n "$left" ]] || return 0
  say "processes outlived the tests:"
  printf '%s\n' "$left" >&2
  live_end_left
  left="$(live_left "$@")"
  if [[ -n "$left" ]]; then
    say "these still run, end them by hand:"
    printf '%s\n' "$left" >&2
  fi
  return 1
}

# Ends what a killed test left for good: OpenCode's services, and the daemon's shims, which wait half an hour for the next
# daemon. OpenCode gives its plugins 10 s, so after 15 s of TERM comes KILL.
live_end_left() {
  local signal=TERM tries pids
  for tries in $(seq 80); do
    pids="$(live_holders | awk '{ n = split($2, at, "/") } at[n] ~ /^\.?opencode/ || at[n] " " $3 == "ccm _shim" { print $1 }')"
    [[ -n "$pids" ]] || return 0
    if [[ $tries -gt 75 ]]; then signal=KILL; fi
    if [[ $tries == 1 || $signal == KILL ]]; then
      # shellcheck disable=SC2086
      kill "-$signal" $pids 2>/dev/null || true
    fi
    sleep 0.2
  done
}
