# The chat checks (docs/notes/chat-pane.md), sourced by proofs and scripts/pane; they drive the
# running copy. Each exits 0, 1 with one line per fault, or 2 when it could not judge.

_CC_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
_CC_LIB="$_CC_ROOT/scripts/proofs/lib"
_cc_ui() { "$_CC_ROOT/scripts/ui" "$@" >/dev/null; }
_cc_py() { python3 "$_CC_LIB/pane_lib.py" "$@"; }
_cc_page() { _cc_py page "$1"; }

# chat_check_reload SESSION, open with its turn ended: every row its transcript draws sits where it sat, and its view at
# the end has the same pixels, after a page reload and reselect. In a bash of its own, since errexit is ignored in a function called from `if` or `||`.
chat_check_reload() { bash "$_CC_LIB/chat-checks.sh" reload "$@"; }

_cc_reload() {
  local sid="${1:?usage: chat_check_reload SESSION}" dir row faults rc=0
  row="[data-session-id=\"$sid\"]"
  dir="$(sed -n 's/^state=//p' <<<"$("$_CC_ROOT/scripts/agent-app.sh" paths)")/chat-checks/reload-$sid"
  if [[ "$(_cc_page "paneOpen(\"$sid\")")" != true ]]; then
    echo "chat_check_reload: session $sid is not the one open" >&2
    exit 2
  fi
  if [[ "$(_cc_page 'paneBusy()')" != false ]]; then
    echo "chat_check_reload: session $sid's turn is still running" >&2
    exit 2
  fi
  rm -rf "$dir"
  mkdir -p "$dir"
  _cc_capture "$dir" streamed
  # The eval answers before the reload it schedules, so the wait is on a marker only the old page has.
  _cc_ui js --body 'window.__ccReloading = true; setTimeout(() => location.reload(), 0); return true'
  _cc_ui until '!window.__ccReloading' --timeout 15
  _cc_ui wait '#root > *' --timeout 15
  _cc_ui until "!!document.querySelector('$row')" --timeout 15
  _cc_ui js "document.querySelector('$row').scrollIntoView({block: 'center'})"
  _cc_ui click "$row"
  _cc_ui until "document.querySelectorAll('[data-seg-id]').length > 0" --timeout 15
  _cc_capture "$dir" reloaded
  if [[ "$(_cc_page "paneOpen(\"$sid\")")" != true ]]; then
    echo "chat_check_reload: session $sid did not open again after the reload" >&2
    exit 2
  fi
  faults="$(_cc_py same "$dir/streamed.rows.json" "$dir/reloaded.rows.json" "$dir/streamed.png" "$dir/reloaded.png")" || rc=$?
  if [[ $rc -eq 1 ]]; then
    printf '%s\n' "$faults"
    echo "chat_check_reload $sid: streamed $dir/streamed.png, reloaded $dir/reloaded.png" >&2
  fi
  exit "$rc"
}

_cc_capture() {
  if [[ "$(_cc_page 'paneToBottom()')" != true ]]; then
    echo "chat_check_reload: the transcript did not settle ($2)" >&2
    exit 2
  fi
  _cc_ui unhover
  _cc_page 'paneRows()' >"$1/$2.rows.json"
  _cc_ui snap "$1/$2.png" --still --element '.no-native-scrollbar.overflow-y-auto'
}

# chat_check_no_raw_json: no live tool block in the main window draws its input as a JSON object or array.
chat_check_no_raw_json() { _cc_py raw-json; }

# chat_expect STATE[+MODE][@WxH] CHECK CMD…: 0 when each of CMD's fault lines is a listed fault's and each listed one
# (but a kept one) still shows; 1 naming a new fault or a listed one gone; CMD's own exit when not 0 or 1.
chat_expect() {
  local state="$1" check="$2" rc=0 out
  shift 2
  out="$("$@")" || rc=$?
  if [[ $rc -gt 1 ]]; then printf '%s\n' "$out"; return "$rc"; fi
  [[ $rc -eq 1 ]] || out=""
  _cc_py expect "$_CC_LIB/known-faults" "$state" "$check" <<<"$out"
}

_cc_usage='usage: bash scripts/proofs/lib/chat-checks.sh expect STATE[+MODE][@WxH] covered|chat_check_no_raw_json|chat_check_reload [SESSION]
  runs the check on the copy as it is and judges it against known-faults, as chat_expect does in a proof: 0 when its
  faults are the listed ones, 1 naming a new fault or a listed one that no longer shows, 2 when it could not run.
  A known-faults line without +MODE holds in every mode and one without @WxH at every size; a kept fault passes
  shown or gone. +MODE names the mode the copy is in (compact, wide): set it first, as scripts/pane does.
  Or source the file for chat_check_* and chat_expect.'

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  set -euo pipefail
  case "${1:-}" in
    -h | --help) echo "$_cc_usage"; exit 0 ;;
    expect)
      [[ $# -ge 3 ]] || { echo "$_cc_usage" >&2; exit 2; }
      case "$3" in
        covered) chat_expect "$2" covered "$_CC_ROOT/scripts/ui" check covered ;;
        chat_check_no_raw_json) chat_expect "$2" chat_check_no_raw_json chat_check_no_raw_json ;;
        chat_check_reload) chat_expect "$2" chat_check_reload chat_check_reload "${4:?chat_check_reload takes the id of the open session}" ;;
        *) echo "$_cc_usage" >&2; exit 2 ;;
      esac
      ;;
    reload)
      # A step that fails is a check that could not run, not a fault.
      trap 'exit 2' ERR
      _cc_reload "${2:-}"
      ;;
    *) echo "$_cc_usage" >&2; exit 2 ;;
  esac
fi
