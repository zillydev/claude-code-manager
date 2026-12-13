# client/scripts/live-signins.sh: sourced by every live runner (client/scripts/live-tests.sh, scripts/orch-live.sh), which
# defines `say` and `$CLIENT` first. `live_signins` drops every inherited variable that could sign a CLI in another way
# or point it at another store, needs claude and agy on PATH, exports the Claude token (~/.claude-code-oauth-token as
# CLAUDE_CODE_OAUTH_TOKEN) and the signed-in agy home's .gemini (CCM_LIVE_AGY_AUTH), and sets TMPDIR to this user's own
# temp dir, exiting 2 naming the one-time sign-in when either is missing or when that temp dir lies in the user's own
# folders. `live_versions RUN` prints each CLI's version, asked in RUN, and hands down a copy of ~/.codex/auth.json in
# RUN with an empty refresh token (CCM_LIVE_CODEX_AUTH), or says why the Codex tests skip. `live_leaks RUN` prints every
# process group and session a test recorded under RUN (live_sandbox.rs `record`) that outlives it.

live_signins() {
  # Nothing inherited may sign a CLI in another way or point it at another store: the sandboxes' own sign-ins only.
  for v in $(compgen -e); do
    if [[ "$v" =~ ^(AGY_|GEMINI_|ANTIGRAVITY_|CLAUDE|CCM_AGY_|CCM_LIVE_|ANTHROPIC_|GOOGLE_|CODEX_|OPENAI_) ]]; then unset "$v"; fi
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

live_versions() {
  local RUN="$1"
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
    (umask 077 && python3 -I -c '
  import datetime, json, sys
  auth = json.load(open(sys.argv[1]))
  auth.setdefault("tokens", {})["refresh_token"] = ""
  auth["last_refresh"] = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ")
  open(sys.argv[2], "w").write(json.dumps(auth))
  ' "$CODEX_AUTH" "$RUN/codex-auth.json")
    export CCM_LIVE_CODEX_AUTH="$RUN/codex-auth.json"
  fi
}

# Every process group the tests recorded that still has a member, and every process naming a session they recorded:
# one file per record (ccm-core/tests/shared/live_sandbox.rs `record`), so parallel tests never interleave.
live_leaks() {
  local RUN="$1"
  local pgid id
  while read -r pgid; do
    if [[ -n "$pgid" ]] && kill -0 -- "-$pgid" 2>/dev/null; then echo "group $pgid: $(pgrep -g "$pgid" | tr '\n' ' ')"; fi
  done < <(cat "$RUN"/groups/* 2>/dev/null)
  while read -r id; do
    [[ -n "$id" ]] && pgrep -lf "$id" || true
  done < <(cat "$RUN"/sessions/* 2>/dev/null)
}
