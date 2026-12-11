#!/usr/bin/env bash
# scripts/real-agy.sh against a fixture HOME and a stub `agy`; the claim itself (scripts/lane-lib.sh) is
# scripts/tests/real_claude_test.sh's.
set -euo pipefail

SCRIPTS="$(cd "$(dirname "$0")/.." && pwd)"
LANE="$SCRIPTS/real-agy.sh"
CHECKOUT="$(cd "$(dirname "$0")/../.." && pwd)"
TMPS=()
unset XDG_CONFIG_HOME
BASE_PATH="$PATH"

cleanup() {
  local d
  for d in "${TMPS[@]+"${TMPS[@]}"}"; do rm -rf "$d"; done
}

fail() { printf 'FAIL %s: %s\n' "${FUNCNAME[1]}" "$*" >&2; exit 1; }

# Fresh HOME with a signed-in agy home, and a stub `agy` that is signed in where its $HOME holds a token file and
# otherwise prints what it ran with.
fixture() {
  HOME="$(mktemp -d)"
  TMPS+=("$HOME")
  export HOME
  AH="$HOME/.config/claude-code-manager/agents/agy-home"
  ROOT="$AH/.gemini/antigravity-cli"
  mkdir -p "$ROOT/conversations" "$ROOT/brain/x" "$ROOT/cache" "$HOME/bin"
  echo token >"$ROOT/stub-token"
  echo '{"onboardingComplete":true}' >"$ROOT/cache/onboarding.json"
  : >"$ROOT/conversations/x.db"
  : >"$ROOT/history.jsonl"
  cat >"$HOME/bin/agy" <<'STUB'
#!/usr/bin/env bash
if [[ "${1:-}" == models ]]; then
  [[ "${AGY_CLI_FORCE_FILE_TOKEN_STORAGE:-}" == 1 ]] || { echo "missing AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1" >&2; exit 1; }
  if [[ -f "$HOME/.gemini/antigravity-cli/stub-token" ]]; then echo "Available models:"; else echo "Error: Please sign in to view available models."; exit 1; fi
  exit 0
fi
echo "home=$HOME cwd=$PWD file_store=${AGY_CLI_FORCE_FILE_TOKEN_STORAGE:-} key=${GEMINI_API_KEY:-} agy=${AGY_ACCOUNT:-} claude=${CLAUDE_CONFIG_DIR:-}"
STUB
  chmod +x "$HOME/bin/agy"
  PATH="$HOME/bin:$BASE_PATH"
}

path_and_root_follow_xdg_then_home() {
  fixture
  [[ "$("$LANE" path)" == "$AH" && "$("$LANE" root)" == "$ROOT" ]] || fail "home: $("$LANE" path) $("$LANE" root)"
  [[ "$(XDG_CONFIG_HOME=/x "$LANE" path)" == /x/claude-code-manager/agents/agy-home ]] || fail "xdg"
  echo "ok path_and_root_follow_xdg_then_home"
}

status_reads_the_sign_in() {
  fixture
  [[ "$("$LANE" status)" == *"login=yes"* ]] || fail "signed in: $("$LANE" status)"
  rm "$ROOT/stub-token"
  [[ "$("$LANE" status)" == *"login=no"* ]] || fail "signed out"
  rm -rf "$AH"
  [[ "$("$LANE" status)" == *"login=no"* ]] || fail "no home"
  [[ ! -e "$AH" ]] || fail "status made the home"
  echo "ok status_reads_the_sign_in"
}

claim_holds_its_own_lane() {
  fixture
  echo '{"model": "Gemini 4 Neon (High)", "trustedWorkspaces": ["/w"]}' >"$ROOT/settings.json"
  "$LANE" claim --pid $$ 2>/dev/null || fail "claim"
  python3 -I -c 'import json, sys; d = json.load(open(sys.argv[1])); assert d == {"model": "Gemini 3.8 Flash (Low)", "trustedWorkspaces": ["/w"]}, d' \
    "$ROOT/settings.json" || fail "settings"
  [[ "$(sed -n 1p "$HOME/.config/claude-code-manager/agents/agy-holder")" == "$CHECKOUT" ]] || fail "holder"
  [[ ! -e "$HOME/.config/claude-code-manager/agents/holder" ]] || fail "took the claude lane's holder"
  [[ "$("$LANE" status)" == *"holder=$CHECKOUT"* ]] || fail "status"
  "$LANE" release 2>/dev/null
  [[ "$("$LANE" holder)" == free ]] || fail "release"
  echo "ok claim_holds_its_own_lane"
}

reset_empties_sessions_and_keeps_the_sign_in() {
  fixture
  "$LANE" reset 2>/dev/null || fail "reset"
  [[ -d "$ROOT/conversations" && -z "$(ls -A "$ROOT/conversations")" ]] || fail "conversations: $(ls -A "$ROOT/conversations")"
  [[ ! -e "$ROOT/brain" && ! -e "$ROOT/history.jsonl" ]] || fail "sessions left"
  [[ -f "$ROOT/stub-token" && -f "$ROOT/cache/onboarding.json" ]] || fail "sign-in gone"
  echo "ok reset_empties_sessions_and_keeps_the_sign_in"
}

login_runs_agy_under_the_home_without_other_credentials() {
  fixture
  local out
  out="$(GEMINI_API_KEY=k AGY_ACCOUNT=a CLAUDE_CONFIG_DIR=/c "$LANE" login 2>/dev/null)"
  [[ "$out" == "home=$AH cwd=$AH/workspace file_store=1 key= agy= claude=" ]] || fail "$out"
  echo "ok login_runs_agy_under_the_home_without_other_credentials"
}

# The fixture HOME's .gemini stands in for the real ~/.gemini; the agy home is replaced by a link to it, into it (also
# dangling), to HOME, to a folder holding it but no ~/.claude (the real .gemini itself a link there), or by a home of
# its own whose .gemini links to it, and every command that writes, deletes or runs agy there refuses and leaves it
# as it was.
refuses_a_home_linked_to_the_real_gemini() {
  local target real rc out
  for target in root inside dangling home parent nested; do
    fixture
    real="$HOME/.gemini"
    if [[ $target == parent ]]; then
      real="$HOME/store/.gemini"
      mkdir -p "$real"
      ln -s "$real" "$HOME/.gemini"
    fi
    mkdir -p "$real/antigravity-cli/conversations" "$real/antigravity-cli/brain/y"
    echo '{"model": "Gemini 4 Neon (High)"}' >"$real/antigravity-cli/settings.json"
    echo token >"$real/antigravity-cli/stub-token"
    : >"$real/antigravity-cli/conversations/y.db"
    : >"$real/antigravity-cli/history.jsonl"
    rm -rf "$AH"
    case "$target" in
      root) ln -s "$real" "$AH" ;;
      inside) mkdir -p "$real/lane" && ln -s "$real/lane" "$AH" ;;
      dangling) ln -s "$real/not-yet" "$AH" ;;
      home) ln -s "$HOME" "$AH" ;;
      parent) ln -s "$HOME/store" "$AH" ;;
      nested) mkdir -p "$AH" && ln -s "$real" "$AH/.gemini" ;;
    esac
    rc=0
    out="$("$LANE" claim --pid $$ 2>&1)" || rc=$?
    [[ $rc == 1 && "$out" == *"contains the real ~/.gemini"* ]] || fail "$target: claim exit $rc: $out"
    [[ ! -e "$HOME/.config/claude-code-manager/agents/agy-holder" ]] || fail "$target: claimed"
    rc=0
    out="$("$LANE" status 2>&1)" || rc=$?
    [[ $rc == 1 && "$out" != *login=* ]] || fail "$target: status exit $rc: $out"
    rc=0
    "$LANE" reset 2>/dev/null || rc=$?
    [[ $rc == 1 ]] || fail "$target: reset exit $rc"
    rc=0
    out="$("$LANE" login 2>&1)" || rc=$?
    [[ $rc == 1 && "$out" != *home=* ]] || fail "$target: login exit $rc: $out"
    [[ "$(cat "$real/antigravity-cli/settings.json")" == '{"model": "Gemini 4 Neon (High)"}' ]] ||
      fail "$target: wrote the real settings.json"
    [[ -e "$real/antigravity-cli/conversations/y.db" && -d "$real/antigravity-cli/brain/y" &&
      -e "$real/antigravity-cli/history.jsonl" ]] || fail "$target: deleted from the real root: $(ls -A "$real/antigravity-cli")"
    [[ ! -e "$real/not-yet" && ! -e "$real/workspace" && ! -e "$HOME/workspace" && ! -e "$HOME/store/workspace" ]] ||
      fail "$target: made folders around the real root"
  done
  echo "ok refuses_a_home_linked_to_the_real_gemini"
}

for t in path_and_root_follow_xdg_then_home status_reads_the_sign_in claim_holds_its_own_lane \
  reset_empties_sessions_and_keeps_the_sign_in login_runs_agy_under_the_home_without_other_credentials \
  refuses_a_home_linked_to_the_real_gemini; do
  (trap 'rc=$?; cleanup; exit $rc' EXIT; "$t")
done
echo "all ok"
