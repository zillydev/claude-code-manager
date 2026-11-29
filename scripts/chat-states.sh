# The chat pane's states (docs/notes/chat-pane.md), for proofs, scripts/pane and scripts/state:
# state_list; state_reach NAME, held, printing its session id; state_release NAME; state_again NAME (see _CS_AGAIN).

# Needs PROOF_SANDBOX, the copy's Claude sandbox written by chat-states-fixture.sh and long-fixture.sh (agy-session also
# needs agy-fixture.sh in the copy's Agy sandbox). A state the copy cannot reach again exits 2, saying why.

# Each state is _st_<name> reach|release, on a fixture session of its own except the two long states, which share
# long-fixture.sh's session and so are reached one after the other, and details-open and recall, which open history's.
_CS_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
_CS_BOX='[data-chat-composer] textarea'
_CS_SCROLLER='.no-native-scrollbar.overflow-y-auto'

_cs_ui() { "$_CS_ROOT/scripts/ui" "$@" >/dev/null; }
_cs_hold() { "$_CS_ROOT/scripts/hold" --sandbox "$PROOF_SANDBOX" "$@"; }
_cs_js() { python3 -I -c 'import json, sys; print(json.dumps(sys.argv[1]))' "$1"; }
_cs_uuid5() { python3 -I -c 'import sys, uuid; print(uuid.uuid5(uuid.UUID(sys.argv[1]), sys.argv[2]))' "$1" "$2"; }
# The namespaces chat-states-fixture.sh, long-fixture.sh and agy-fixture.sh name their sessions in.
_cs_sid() { _cs_uuid5 5c1a7e0d-2b4f-4c8e-9a3d-7e7e7e7e7e7e "$1"; }
_cs_long_sid() { _cs_uuid5 0a9f3c62-81d4-4b57-b6e1-4d4d4d4d4d4d long; }
_cs_agy_sid() { _cs_uuid5 a6f1c0de-7b1d-4c5e-9d2a-0a0a0a0a0a0a session-B; }
_cs_row() { printf '[data-session-id="%s"]' "$1"; }

# Selects a session's row, scrolled into view first: the sidebar lists more rows than a short window shows.
_cs_open() {
  local sid="${1:-$CS_SID}" w="${2:-main}" row
  row="$(_cs_row "$sid")"
  if ! _cs_ui -w "$w" until "!!document.querySelector($(_cs_js "$row"))" --timeout 10; then
    echo "state: $CS_NAME: no session $sid in the copy (is the sandbox written by its fixture?)" >&2
    return 2
  fi
  _cs_ui -w "$w" js "document.querySelector($(_cs_js "$row")).scrollIntoView({block: 'center'})"
  _cs_ui -w "$w" click "$row"
}

_cs_box() { _cs_ui -w "${1:-main}" wait "$_CS_BOX" --timeout 10; }
_cs_send() {
  local at
  # A prompt sent to a held session would queue behind the hold and reach the state a second time.
  at="$(_cs_hold at --session "$CS_SID" 2>/dev/null || true)"
  if [[ -n "$at" ]]; then
    echo "state: $CS_NAME: session $CS_SID is held at $at; scripts/state release $CS_NAME first" >&2
    return 2
  fi
  _cs_send_anyway "$@"
}
_cs_send_anyway() {
  _cs_box "${2:-main}"
  _cs_ui -w "${2:-main}" click "$_CS_BOX"
  _cs_ui -w "${2:-main}" type "$1"
  _cs_ui -w "${2:-main}" key Enter
}
_cs_clear_box() {
  _cs_ui click "$_CS_BOX"
  _cs_ui key cmd+a
  _cs_ui key Backspace
}

# Marks: JS expressions `scripts/ui until` waits on.
# A live mark sits on its row; an older base (scripts/pane --base) nests its rows in a live area instead.
_cs_live_block() { printf '[...document.querySelectorAll("[data-chat-block][data-chat-live], [data-chat-live] [data-chat-block]")].some((b) => b.innerText.includes(%s))' "$(_cs_js "$1")"; }
_cs_live_prompt() { printf '[...document.querySelectorAll("[data-chat-prompt][data-chat-live], [data-chat-live] [data-chat-prompt]")].some((p) => p.innerText.includes(%s))' "$(_cs_js "$1")"; }
# A row of the dock's queue holding TEXT.
_cs_queued_row() { printf '[...document.querySelectorAll("[data-chat-queued]")].some((r) => r.innerText.includes(%s))' "$(_cs_js "$1")"; }
_cs_rows_queued() { printf 'document.querySelectorAll("[data-chat-queued]").length === %s' "$1"; }
# No reply header after the prompt holding TEXT: the reply draws nothing yet, or was stopped before it did.
_cs_no_head_after() {
  printf '(() => { const p = [...document.querySelectorAll(%s)].find((e) => e.innerText.includes(%s)); return !!p && ![...document.querySelectorAll("[data-turn-head]")].some((h) => p.compareDocumentPosition(h) & Node.DOCUMENT_POSITION_FOLLOWING); })()' "$(_cs_js '[data-seg-id$=":user-text"]')" "$(_cs_js "$1")"
}
_cs_settled() { printf '[...document.querySelectorAll("[data-seg-id]")].some((e) => !e.closest("[data-chat-live]") && e.innerText.includes(%s))' "$(_cs_js "$1")"; }
_cs_box_is() { printf 'document.querySelector(%s)?.value === %s' "$(_cs_js "$_CS_BOX")" "$(_cs_js "$1")"; }
# On screen, not only in the DOM: visible, and the topmost element at its centre.
_cs_painted() {
  printf '((e) => { if (!e?.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return false; const r = e.getBoundingClientRect(); return r.width > 0 && e.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)); })(document.querySelector(%s))' "$(_cs_js "$1")"
}
_cs_shows() { printf 'document.body.innerText.includes(%s)' "$(_cs_js "$1")"; }
# The terminal wraps a long line anywhere, so its text is compared with whitespace removed.
_cs_terminal_shows() {
  printf '[...document.querySelectorAll(".xterm-rows")].map((r) => r.innerText).join("").replace(/\\s+/g, "").includes(%s)' \
    "$(_cs_js "$(printf %s "$1" | tr -d '[:space:]')")"
}
_cs_running() { printf '!!document.querySelector(%s)' "$(_cs_js "$(_cs_row "$1") span[title=\"Claude is working in this session\"]")"; }
# A state with no hold, reached again, is drawn when its transcript has more rows than before the reach.
_cs_rows() { "$_CS_ROOT/scripts/ui" -w "${1:-main}" js 'document.querySelectorAll("[data-seg-id]").length'; }
_cs_more_rows() { printf 'document.querySelectorAll("[data-seg-id]").length > %s' "$1"; }
_cs_idle_mark='!document.querySelector("[data-chat-stop]") && !document.querySelector("[data-chat-prompt][data-chat-live], [data-chat-block][data-chat-live], [data-chat-live] [data-chat-prompt], [data-chat-live] [data-chat-block], [data-chat-working]")'

# Releases every hold the session's stand-in is at, then waits for the open session's turn to end.
_cs_release_turn() {
  if [[ -n "$(_cs_hold at --session "$CS_SID" 2>/dev/null)" ]]; then _cs_hold release all --session "$CS_SID"; fi
  _cs_ui until "$_cs_idle_mark" --timeout 15
}
# Waits until the request card takes Enter and clicks: performance.now() past its data-ready-at, a page condition; a
# card drawn without one (a base walk's) takes them at once.
_cs_card_ready() {
  _cs_ui until '(() => { const c = document.querySelector("[data-chat-question], [data-chat-permission]"); return !!c && (c.dataset.readyAt === undefined || performance.now() >= Number(c.dataset.readyAt)); })()' --timeout 10
}
# Ends the hold at a pending question and answers it with first options by pointer: each part in turn (the card moves
# to the next part on a pick), and a multi-select sent with the button, since a pick there only ticks. Never Enter,
# which over a draft would answer with it.
_cs_answer() {
  _cs_release_turn_hold_only
  local card='document.querySelector("[data-chat-question]")' before
  while [[ "$("$_CS_ROOT/scripts/ui" js "!!$card")" == true ]]; do
    _cs_card_ready
    before="$("$_CS_ROOT/scripts/ui" js "JSON.stringify($card.innerText + $card.dataset.chatPart)")"
    _cs_ui click '[data-chat-question] [data-chat-option]'
    if [[ "$("$_CS_ROOT/scripts/ui" js "$card?.hasAttribute('data-chat-multi') === true")" == true ]]; then
      _cs_ui click '[data-chat-role="answer"]'
    fi
    _cs_ui until "!$card || $card.innerText + $card.dataset.chatPart !== $before" --timeout 10
  done
  _cs_ui until "$_cs_idle_mark" --timeout 15
}
_cs_release_turn_hold_only() {
  if [[ -n "$(_cs_hold at --session "$CS_SID" 2>/dev/null)" ]]; then _cs_hold release all --session "$CS_SID"; fi
}
# A page reload, waited out by a marker the old page holds and the new one does not. Scheduled, so the eval answers
# before the page goes.
_cs_reload() {
  _cs_ui js --body 'window.__csOld = true; setTimeout(() => location.reload(), 0); return true'
  _cs_ui until '!window.__csOld' --timeout 15
  _cs_ui wait '#root > *' --timeout 15
}
# A turn's own session's stand-in must not be running yet, for states drawn while a host starts.
_cs_fresh_host() {
  if _cs_hold at --session "$CS_SID" >/dev/null 2>&1; then
    echo "state: $CS_NAME: session $CS_SID's host already runs; restart the copy to reach it again" >&2
    return 2
  fi
}

# --- At rest ---

_st_history() {
  CS_SID="$(_cs_sid history)"
  [[ $1 == reach ]] || return 0
  _cs_open
  CS_MARK="$(_cs_settled "starts the hidden copy")"
}

_st_history-draft() {
  CS_SID="$(_cs_sid history-draft)"
  local draft
  draft="$(printf 'line %s of a ten-line draft\n' 1 2 3 4 5 6 7 8 9 10)"
  if [[ $1 == release ]]; then _cs_clear_box; return; fi
  _cs_open
  _cs_box
  _cs_ui paste "$_CS_BOX" --text "$draft"
  CS_MARK="$(_cs_box_is "$draft")"
}

_cs_visible() { printf '(document.querySelector(%s)?.getBoundingClientRect().height ?? 0) > 0' "$(_cs_js "$1")"; }

_cs_details_shown() { [[ "$("$_CS_ROOT/scripts/ui" js "$(_cs_visible '[data-details-popover]')")" == true ]]; }

# A click outside the popover closes it, as scripts/pane's mode switch in Settings does: its reach opens it again.
_st_details-open() {
  CS_SID="$(_cs_sid history)"
  if [[ $1 == release ]]; then
    if _cs_details_shown; then _cs_ui click '[data-details-toggle]'; fi
    _cs_ui until "!($(_cs_visible '[data-details-popover]'))" --timeout 5
    return
  fi
  _cs_open
  _cs_ui until "$(_cs_settled "starts the hidden copy")" --timeout 15
  if ! _cs_details_shown; then _cs_ui click '[data-details-toggle]'; fi
  CS_MARK="$(_cs_visible '[data-details-popover]')"
}

# The newest of history's two prompts, which ↑ in an empty box brings back.
_st_recall() {
  CS_SID="$(_cs_sid history)"
  if [[ $1 == release ]]; then _cs_clear_box; return; fi
  _cs_open
  _cs_box
  _cs_clear_box
  _cs_ui key ArrowUp
  CS_MARK="$(_cs_box_is 'which scripts drive the app?')"
}

_cs_new_session() {
  _cs_ui click 'text=+ Claude'
  _cs_ui click 'input[placeholder^="paste a directory"]'
  _cs_ui type "$PROOF_SANDBOX/work"
  _cs_ui click 'text=Create'
}

_st_new-session() {
  CS_SID=-
  [[ $1 == reach ]] || return 0
  _cs_new_session
  CS_MARK='!!document.querySelector("[data-new-session]")'
}

# A draft left there stays with the folder for its next new session, so release empties the box.
_st_new-session-draft() {
  CS_SID=-
  if [[ $1 == release ]]; then _cs_clear_box; return; fi
  _cs_new_session
  _cs_ui wait '[data-recent-session]' --timeout 10
  _cs_box
  _cs_ui click "$_CS_BOX"
  _cs_ui type 'a draft on the start screen'
  CS_MARK="!!document.querySelector('[data-new-session]') && $(_cs_box_is 'a draft on the start screen')"
}

_st_agy-session() {
  CS_SID="$(_cs_agy_sid)"
  [[ $1 == reach ]] || return 0
  if ! _cs_ui until "!!document.querySelector($(_cs_js "$(_cs_row "$CS_SID")"))" --timeout 5; then
    echo "state: agy-session needs scripts/agy-fixture.sh in the copy's Agy sandbox" >&2
    return 2
  fi
  _cs_open
  CS_MARK='document.querySelectorAll("[data-seg-id]").length > 0 && !document.querySelector("[data-chat-composer]")'
}

# --- A turn ---

_st_starting() {
  CS_SID="$(_cs_sid starting)"
  if [[ $1 == release ]]; then _cs_release_turn; return; fi
  _cs_fresh_host
  _cs_open
  _cs_hold set start
  _cs_send 'start me'
  CS_HOLD=start
  CS_MARK="$(_cs_live_prompt 'start me') && document.querySelector('[data-chat-slot=\"activity\"]')?.innerText.includes('Starting Claude…') === true"
}

_st_thinking() {
  CS_SID="$(_cs_sid thinking)"
  if [[ $1 == release ]]; then _cs_release_turn; return; fi
  _cs_open
  _cs_send 'think hold=thinking'
  CS_HOLD=thinking
  # Thinking streams empty at the default display, which draws nothing: the activity row says Claude is thinking.
  CS_MARK="!!document.querySelector('[data-chat-stop]') && !document.querySelector('[data-chat-block][data-chat-live]') && $(_cs_no_head_after 'think hold=thinking')"
}

_st_text-mid-sentence() {
  CS_SID="$(_cs_sid text-mid-sentence)"
  if [[ $1 == release ]]; then _cs_release_turn; return; fi
  _cs_open
  _cs_send 'write hold=text'
  CS_HOLD=text
  CS_MARK="$(_cs_live_block 'Echo: w')"
}

# A turn sent with its holds, released by releasing them.
_cs_turn() {
  if [[ $1 == release ]]; then _cs_release_turn; return; fi
  _cs_open
  _cs_send "$2"
  CS_HOLD="$3"
  CS_MARK="$4"
}
_cs_live_stop='!!document.querySelector("[data-chat-stop]")'
# The stop line, or on an older base the marker drawn as a prompt.
_cs_stopped_mark="(!!document.querySelector('[data-turn-interrupted]') || $(_cs_settled '[Request interrupted by user]'))"

_st_text-mid-code() {
  CS_SID="$(_cs_sid text-mid-code)"
  _cs_turn "$1" 'code hold=code' code "$(_cs_live_block 'def a')"
}

_st_markdown() {
  CS_SID="$(_cs_sid markdown)"
  [[ $1 == reach ]] || return 0
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send 'md please'
  CS_MARK="$_cs_idle_mark && $(_cs_more_rows "$rows") && !!document.querySelector('[data-seg-id] table')"
}

_st_input-bash() {
  CS_SID="$(_cs_sid input-bash)"
  _cs_turn "$1" 'tool bash hold=input' input "$(_cs_live_block 'Bash')"
}

_st_input-edit() {
  CS_SID="$(_cs_sid input-edit)"
  # input:1 is the Read of the file the Edit changes.
  _cs_turn "$1" 'tool edit hold=input:2' input:2 "$(_cs_live_block 'Edit')"
}

_st_input-write-300() {
  CS_SID="$(_cs_sid input-write-300)"
  _cs_turn "$1" 'tool write lines=300 hold=input' input "$(_cs_live_block 'Write')"
}

_st_tool-running() {
  CS_SID="$(_cs_sid tool-running)"
  _cs_turn "$1" 'tool bash hold=running' running "$_cs_live_stop && $(_cs_shows 'echo hello from bash')"
}

# --- A reply of several messages (turn-reply.jsonl's shape) ---

# Held half way through the Edit's input, its live card opened.
_st_reply-input-edit() {
  CS_SID="$(_cs_sid reply-input-edit)"
  if [[ $1 == release ]]; then _cs_release_turn; return; fi
  _cs_open
  # input:1 is the Read the reply makes first.
  _cs_send 'reply please hold=input:2'
  _cs_hold wait input:2 --session "$CS_SID" --timeout 30
  _cs_ui until "$(_cs_live_block 'Edit')" --timeout 15
  # The Read before it may still be handing over: the Edit's own name, not the first live card.
  _cs_ui click 'text=Edit:'
  CS_HOLD=input:2
  CS_MARK='[...document.querySelectorAll("[data-chat-block=\"tool\"][data-chat-live]")].some((n) => n.innerText.startsWith("Edit") && n.closest("button").innerText.includes("▾"))'
}

_st_reply-table() {
  CS_SID="$(_cs_sid reply-table)"
  _cs_turn "$1" 'reply table hold=table' table "$(_cs_live_block 'Here is what changed')"
}

_st_reply-settled() {
  CS_SID="$(_cs_sid reply-settled)"
  [[ $1 == reach ]] || return 0
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send 'reply please'
  CS_MARK="$_cs_idle_mark && $(_cs_more_rows "$rows") && $(_cs_settled 'Done: notes.txt now starts with omega')"
}

# turn-reply.jsonl's own session file, opened whole: the reply as a real file holds it.
_st_reopened-real() {
  CS_SID="$(_cs_sid reopened-real)"
  [[ $1 == reach ]] || return 0
  if [[ -z "$(find "$PROOF_SANDBOX/projects" -name "$CS_SID.jsonl" 2>/dev/null)" ]]; then
    echo "state: reopened-real needs scenario: the turn-reply.jsonl recording, which its fixture writes" >&2
    return 2
  fi
  _cs_open
  CS_MARK="$(_cs_settled 'Done: I replaced')"
}

# A collapsed tool row draws no result, but its message group lists the lines it holds: a call's, then its result's.
_cs_group_lines() {
  printf '[...document.querySelectorAll("[data-msg-uuids]")].pop()?.dataset.msgUuids.split(" ").length === %s' "$1"
}

_st_tools-three() {
  CS_SID="$(_cs_sid tools-three)"
  _cs_turn "$1" 'tools 3 hold=result:3' result:3 "$_cs_live_stop && $(_cs_group_lines 6)"
}

_st_after-result() {
  CS_SID="$(_cs_sid after-result)"
  _cs_turn "$1" 'tool bash hold=result' result "$_cs_live_stop && $(_cs_group_lines 2)"
}

# `task` ends the turn with the task parked; released, the task ends and a turn of its own reports.
_cs_task() {
  if [[ $1 == release ]]; then
    _cs_release_turn_hold_only
    _cs_ui until "$(_cs_settled "$3")" --timeout 15
    _cs_ui until "$_cs_idle_mark" --timeout 15
    return
  fi
  _cs_open
  _cs_send "$2"
  CS_HOLD=task
  CS_MARK="$4"
}

_st_subagent-running() {
  CS_SID="$(_cs_sid subagent-running)"
  _cs_task "$1" 'agent please hold=task' 'The subagent reports' "$(_cs_settled 'I will report what it finds')"
}

_st_background-idle() {
  CS_SID="$(_cs_sid background-idle)"
  _cs_task "$1" 'bg please hold=task' 'The background command finished' \
    "$(_cs_settled 'started') && !document.querySelector('[data-chat-stop]')"
}

# --- Waiting on the user ---

_cs_question() {
  if [[ $1 == release ]]; then _cs_answer; return; fi
  _cs_open
  _cs_send "$2"
  CS_HOLD=ask
  CS_MARK='!!document.querySelector("[data-chat-question]")'
}

_st_question-one() { CS_SID="$(_cs_sid question-one)"; _cs_question "$1" 'ask one hold=ask'; }

_st_question-several() { CS_SID="$(_cs_sid question-several)"; _cs_question "$1" 'ask me hold=ask'; }
_st_question-parts() { CS_SID="$(_cs_sid question-parts)"; _cs_question "$1" 'ask parts hold=ask'; }
_st_question-multi() { CS_SID="$(_cs_sid question-multi)"; _cs_question "$1" 'ask multi hold=ask'; }
# Its width is the walk's to set: it is drawn at every size.
_st_question-long-700() { CS_SID="$(_cs_sid question-long-700)"; _cs_question "$1" 'ask long hold=ask'; }

_st_question-over-draft() {
  CS_SID="$(_cs_sid question-over-draft)"
  if [[ $1 == release ]]; then _cs_answer; _cs_clear_box; return; fi
  _cs_open
  _cs_send 'ask me hold=@1,ask'
  _cs_hold wait @1 --session "$CS_SID" --timeout 30
  _cs_ui type 'a draft in progress'
  _cs_hold release @1 --session "$CS_SID"
  CS_HOLD=ask
  CS_MARK="!!document.querySelector('[data-chat-question]') && $(_cs_box_is 'a draft in progress')"
}

_cs_permission() {
  if [[ $1 == release ]]; then
    _cs_release_turn_hold_only
    _cs_card_ready
    _cs_ui click '[data-chat-permission] [data-chat-option="allow"]'
    _cs_ui until "$_cs_idle_mark" --timeout 15
    return
  fi
  _cs_open
  _cs_send "$2"
  CS_HOLD=ask
  CS_MARK='!!document.querySelector("[data-chat-permission]")'
}

_st_permission-bash() { CS_SID="$(_cs_sid permission-bash)"; _cs_permission "$1" 'perm bash hold=ask'; }
_st_permission-edit() { CS_SID="$(_cs_sid permission-edit)"; _cs_permission "$1" 'perm edit hold=ask'; }
# A safety check that asks under the host's own arguments; strict, one Claude marks to start on Deny.
_st_permission-guarded() { CS_SID="$(_cs_sid permission-guarded)"; _cs_permission "$1" 'guard hold=ask'; }
_st_permission-strict() { CS_SID="$(_cs_sid permission-strict)"; _cs_permission "$1" 'guard strict hold=ask'; }
_st_question-preview() { CS_SID="$(_cs_sid question-preview)"; _cs_question "$1" 'ask preview hold=ask'; }

# The real CLI never has two requests pending: the question is asked, the Bash call behind it waits its turn.
_st_question-then-permission() {
  CS_SID="$(_cs_sid question-then-permission)"
  if [[ $1 == release ]]; then
    _cs_release_turn_hold_only
    _cs_card_ready
    _cs_ui click '[data-chat-question] [data-chat-option]'
    _cs_ui until '!!document.querySelector("[data-chat-permission]")' --timeout 10
    _cs_card_ready
    _cs_ui click '[data-chat-permission] [data-chat-option="allow"]'
    _cs_ui until "$_cs_idle_mark" --timeout 15
    return
  fi
  _cs_open
  _cs_send 'two please hold=ask'
  CS_HOLD=ask
  CS_MARK="!!document.querySelector('[data-chat-question]') && [...document.querySelectorAll('[data-seg-id\$=\":tool-name\"]')].some((e) => e.innerText.startsWith('Bash'))"
}

# --- Queue and stop ---

# N prompts queued behind a held reply, each ending in SUFFIX; each row waited for, so they queue in order.
_cs_queued() {
  if [[ $1 == release ]]; then _cs_release_turn; return; fi
  _cs_open
  _cs_send 'write hold=text'
  _cs_hold wait text --session "$CS_SID" --timeout 30
  local n
  for n in $(seq "$2"); do
    _cs_send_anyway "queued prompt $n${3:-}"
    _cs_ui until "$(_cs_queued_row "queued prompt $n")" --timeout 10
  done
  CS_HOLD=text
  CS_MARK="$(_cs_rows_queued "$2") && !document.querySelector('[data-chat-queued][data-sending]')"
}
_st_queued-one() { CS_SID="$(_cs_sid queued-one)"; _cs_queued "$1" 1; }
_st_queued-three() { CS_SID="$(_cs_sid queued-three)"; _cs_queued "$1" 3; }

_st_queued-reloaded() {
  CS_SID="$(_cs_sid queued-reloaded)"
  _cs_queued "$1" 3 || return
  [[ $1 == reach ]] || return 0
  _cs_hold wait text --session "$CS_SID" --timeout 30
  _cs_reload
  _cs_open
}

# The reload and the hold's release together: what Claude starts while the snapshot is pending is applied after it.
_st_queued-reloaded-moving() {
  CS_SID="$(_cs_sid queued-reloaded-moving)"
  _cs_queued "$1" 3 ' hold=text' || return
  [[ $1 == reach ]] || return 0
  _cs_hold wait text --session "$CS_SID" --timeout 30
  _cs_ui js --body 'window.__csOld = true; setTimeout(() => location.reload(), 0); return true'
  _cs_hold release text --session "$CS_SID"
  _cs_ui until '!window.__csOld' --timeout 15
  _cs_ui wait '#root > *' --timeout 15
  _cs_open
  CS_MARK="$(_cs_rows_queued 0) && $_cs_live_stop && $(_cs_shows 'queued prompt 3 hold=text')"
}

_st_stopped-with-queued() {
  CS_SID="$(_cs_sid stopped-with-queued)"
  [[ $1 == reach ]] || return 0
  _cs_queued reach 1 || return
  _cs_ui until "$(_cs_live_block 'Echo: w')" --timeout 15
  _cs_ui key Escape
  CS_HOLD=""
  CS_MARK="!!document.querySelector('[data-turn-interrupted]') && $(_cs_rows_queued 0) && $(_cs_settled 'Echo: queued prompt 1') && $_cs_idle_mark"
}

_st_queue-taken-back() {
  CS_SID="$(_cs_sid queue-taken-back)"
  if [[ $1 == release ]]; then _cs_clear_box; _cs_release_turn; return; fi
  _cs_queued reach 2 || return
  _cs_ui click "$_CS_BOX"
  _cs_ui key ArrowUp
  CS_MARK="$(_cs_rows_queued 0) && $(_cs_box_is $'queued prompt 1\n\nqueued prompt 2')"
}

_st_background-followup() {
  CS_SID="$(_cs_sid background-followup)"
  if [[ $1 == release ]]; then
    _cs_release_turn_hold_only
    _cs_ui until "$(_cs_settled 'The background command finished')" --timeout 15
    _cs_ui until "$_cs_idle_mark" --timeout 15
    return
  fi
  _cs_open
  _cs_send 'bg please hold=task,followup'
  _cs_hold wait task --session "$CS_SID" --timeout 30
  _cs_hold release task --session "$CS_SID"
  CS_HOLD=followup
  CS_MARK="$_cs_live_stop && $(_cs_live_block 'The ')"
}

# Three prompts queued under a turn that asks, then a long question over a two-line draft, Enter pressed on it.
_st_question-over-queue() {
  CS_SID="$(_cs_sid question-over-queue)"
  if [[ $1 == release ]]; then _cs_answer; _cs_clear_box; _cs_ui until "$_cs_idle_mark" --timeout 15; return; fi
  _cs_open
  _cs_send 'ask long hold=@1,ask'
  _cs_hold wait @1 --session "$CS_SID" --timeout 30
  local n
  for n in 1 2 3; do
    _cs_send_anyway "queued prompt $n"
    _cs_ui until "$(_cs_queued_row "queued prompt $n")" --timeout 10
  done
  _cs_ui type 'a draft in progress'
  _cs_ui key shift+Enter
  _cs_ui type 'on two lines'
  _cs_hold release @1 --session "$CS_SID"
  _cs_hold wait ask --session "$CS_SID" --timeout 30
  _cs_ui wait '[data-chat-question]' --timeout 10
  _cs_card_ready
  _cs_ui key Enter
  CS_HOLD=ask
  CS_MARK="!!document.querySelector('[data-chat-question]') && !!document.querySelector('[data-chat-refusal]') && $(_cs_rows_queued 3)"
}

_st_stopped-mid-text() {
  CS_SID="$(_cs_sid stopped-mid-text)"
  [[ $1 == reach ]] || return 0
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send 'write hold=text'
  _cs_hold wait text --session "$CS_SID" --timeout 30
  _cs_ui until "$(_cs_live_block 'Echo: w')" --timeout 15
  _cs_ui key Escape
  CS_MARK="$_cs_idle_mark && $(_cs_more_rows "$rows") && $_cs_stopped_mark"
}

# Stopped before Claude wrote anything: the stop line sits in Claude's column under the prompt, with no header.
_st_stopped-thinking() {
  CS_SID="$(_cs_sid stopped-thinking)"
  [[ $1 == reach ]] || return 0
  _cs_open
  _cs_send 'stop while thinking hold=thinking'
  _cs_hold wait thinking --session "$CS_SID" --timeout 30
  _cs_ui until '!!document.querySelector("[data-chat-stop]")' --timeout 15
  _cs_ui key Escape
  CS_MARK="$_cs_idle_mark && !!document.querySelector('[data-turn-interrupted]') && $(_cs_no_head_after 'stop while thinking hold=thinking')"
}

_st_stopped-mid-tool() {
  CS_SID="$(_cs_sid stopped-mid-tool)"
  [[ $1 == reach ]] || return 0
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send 'tool bash hold=running'
  _cs_hold wait running --session "$CS_SID" --timeout 30
  _cs_ui key Escape
  CS_MARK="$_cs_idle_mark && $(_cs_more_rows "$rows") && $_cs_stopped_mark"
}

# --- Ends ---

_st_local-command() {
  CS_SID="$(_cs_sid local-command)"
  [[ $1 == reach ]] || return 0
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send '/context'
  CS_MARK="$_cs_idle_mark && $(_cs_more_rows "$rows") && $_cs_context_output"
}
# /context's output drawn under its command turn.
_cs_context_output='[...document.querySelectorAll("[data-chat-output]")].some((o) => o.closest("[data-msg-uuids]")?.innerText.includes("/context") && o.innerText.includes("Context Usage"))'

# --- The / menu ---

_cs_slash_rows='!!document.querySelector("[data-chat-menu=\"slash\"] [data-chat-command]")'
# A / typed in the box, the menu open with Claude's list: a host must have reported in this folder (control's
# chat-info), so with none yet a turn runs first.
_cs_slash_open() {
  _cs_box
  _cs_ui click "$_CS_BOX"
  _cs_ui type '/'
  _cs_ui wait '[data-chat-menu="slash"]' --timeout 5
  if [[ "$("$_CS_ROOT/scripts/ui" js "$_cs_slash_rows")" != true ]]; then
    _cs_clear_box
    _cs_send 'ready'
    _cs_ui until "$_cs_idle_mark && $(_cs_settled 'Echo: ready')" --timeout 15
    _cs_ui click "$_CS_BOX"
    _cs_ui type '/'
  fi
  _cs_ui until "$_cs_slash_rows" --timeout 5
}
_cs_refusal() { printf '!!document.querySelector("[data-chat-refusal]")?.innerText.includes(%s)' "$(_cs_js "$1")"; }

_st_slash-menu() {
  CS_SID="$(_cs_sid slash-menu)"
  if [[ $1 == release ]]; then _cs_clear_box; return; fi
  _cs_open
  _cs_slash_open
  CS_MARK="$_cs_slash_rows && $(_cs_box_is '/')"
}

_st_slash-menu-filtered() {
  CS_SID="$(_cs_sid slash-menu-filtered)"
  if [[ $1 == release ]]; then _cs_clear_box; return; fi
  _cs_open
  _cs_slash_open
  _cs_ui type 'co'
  CS_MARK='!!document.querySelector("[data-chat-command=\"compact\"][data-active]")'
}

_st_slash-ghost() {
  CS_SID="$(_cs_sid slash-ghost)"
  if [[ $1 == release ]]; then _cs_clear_box; return; fi
  _cs_open
  _cs_slash_open
  _cs_ui type 'slash-c'
  _cs_ui key Tab
  CS_MARK="$(_cs_box_is '/slash-cmd ') && document.querySelector('[data-chat-ghost]')?.innerText === '<word>'"
}

_st_slash-menu-running() {
  CS_SID="$(_cs_sid slash-menu-running)"
  if [[ $1 == release ]]; then _cs_clear_box; _cs_release_turn; return; fi
  _cs_open
  _cs_send 'write hold=text'
  _cs_hold wait text --session "$CS_SID" --timeout 30
  _cs_ui click "$_CS_BOX"
  _cs_ui type '/'
  CS_HOLD=text
  CS_MARK="$_cs_slash_rows && $(_cs_live_block 'Echo: w')"
}

# --- The model menu (piece `model`) ---

_cs_model_rows='!!document.querySelector("[data-chat-menu=\"model\"] [data-model-row]")'
_cs_model_menu='[data-chat-menu="model"]'
# ⌥P from the box, the menu open with Claude's list: with no host reported on this Claude root yet, a turn runs first.
_cs_model_open() {
  _cs_box
  _cs_ui click "$_CS_BOX"
  _cs_ui key alt+p
  _cs_ui wait "$_cs_model_menu" --timeout 5
  if [[ "$("$_CS_ROOT/scripts/ui" js "$_cs_model_rows")" != true ]]; then
    _cs_ui key Escape
    _cs_send 'ready'
    _cs_ui until "$_cs_idle_mark && $(_cs_settled 'Echo: ready')" --timeout 15
    _cs_ui click "$_CS_BOX"
    _cs_ui key alt+p
  fi
  _cs_ui until "$_cs_model_rows" --timeout 5
}
_cs_model_close() { if [[ "$("$_CS_ROOT/scripts/ui" js "!!document.querySelector('$_cs_model_menu')")" == true ]]; then _cs_ui key Escape; fi; }
_cs_model_active() { printf '!!document.querySelector(%s)' "$(_cs_js "[data-model-row=\"$1\"][data-active]")"; }
# ↓ until the row (or "More models", `more`) is highlighted, whatever row the menu opened on.
_cs_model_to() {
  local sel="[data-model-row=\"$1\"][data-active]"
  [[ "$1" == more ]] && sel='[data-model-more][data-active]'
  for _ in 1 2 3 4 5 6 7 8; do
    [[ "$("$_CS_ROOT/scripts/ui" js "!!document.querySelector($(_cs_js "$sel"))")" == true ]] && return 0
    _cs_ui key ArrowDown
  done
  return 1
}
# → until the effort row shows `$1`.
_cs_model_effort_to() {
  for _ in 1 2 3 4 5; do
    [[ "$("$_CS_ROOT/scripts/ui" js "!!document.querySelector('[data-effort-level=\"$1\"][data-shown]')")" == true ]] && return 0
    _cs_ui key ArrowRight
  done
  return 1
}

_st_model-menu() {
  CS_SID="$(_cs_sid model-menu)"
  if [[ $1 == release ]]; then _cs_model_close; return; fi
  _cs_open
  _cs_model_open
  CS_MARK="$_cs_model_rows"
}

_st_model-menu-session() {
  CS_SID="$(_cs_sid model-menu-session)"
  if [[ $1 == release ]]; then _cs_model_close; return; fi
  _cs_open
  _cs_model_open
  _cs_model_to sonnet
  _cs_ui key Tab
  CS_MARK="$(_cs_model_active sonnet) && !!document.querySelector('[data-model-session][data-focused]')"
}

_st_model-menu-max() {
  CS_SID="$(_cs_sid model-menu-max)"
  if [[ $1 == release ]]; then _cs_model_close; return; fi
  _cs_open
  _cs_model_open
  _cs_model_effort_to max
  CS_MARK='!!document.querySelector("[data-effort-level=\"max\"][data-shown]") && !!document.querySelector("[data-model-max]")'
}

# "More models" opened by Enter: the row it held is Haiku 4.5's, which has no effort.
_st_model-menu-more() {
  CS_SID="$(_cs_sid model-menu-more)"
  if [[ $1 == release ]]; then _cs_model_close; return; fi
  _cs_open
  _cs_model_open
  _cs_model_to more
  _cs_ui key Enter
  _cs_model_to claude-haiku-4-5-20251001
  CS_MARK="$(_cs_model_active claude-haiku-4-5-20251001) && document.querySelector('[data-chat-menu=\"model\"]').innerText.includes('Haiku 4.5 has no effort setting')"
}

_st_model-menu-running() {
  CS_SID="$(_cs_sid model-menu-running)"
  if [[ $1 == release ]]; then _cs_model_close; _cs_release_turn; return; fi
  _cs_open
  _cs_model_open
  _cs_ui key Escape
  _cs_send 'write hold=text'
  _cs_hold wait text --session "$CS_SID" --timeout 30
  _cs_ui click "$_CS_BOX"
  _cs_ui key alt+p
  CS_HOLD=text
  CS_MARK="$_cs_model_rows && $(_cs_live_block 'Echo: w') && document.querySelector('[data-chat-menu=\"model\"]').innerText.includes('Claude is working')"
}

_st_model-menu-question() {
  CS_SID="$(_cs_sid model-menu-question)"
  if [[ $1 == release ]]; then _cs_model_close; _cs_answer; return; fi
  _cs_open
  _cs_model_open
  _cs_ui key Escape
  _cs_send 'ask me hold=ask'
  _cs_hold wait ask --session "$CS_SID" --timeout 30
  _cs_card_ready
  _cs_ui click "$_CS_BOX"
  _cs_ui key alt+p
  CS_HOLD=ask
  CS_MARK="$_cs_model_rows && !!document.querySelector('[data-chat-slot=\"request\"] [data-chat-question], [data-chat-slot=\"request\"] [tabindex]')"
}

# Haiku 4.5 picked for this session only (nothing saved): the chip names it with no effort.
_st_model-effortless() {
  CS_SID="$(_cs_sid model-effortless)"
  [[ $1 == reach ]] || return 0
  _cs_open
  _cs_model_open
  _cs_model_to more
  _cs_ui key Enter
  _cs_model_to claude-haiku-4-5-20251001
  _cs_ui key Tab
  _cs_ui key Enter
  CS_MARK='document.querySelector("[data-chat-model]")?.dataset.model?.startsWith("haiku-4-5") === true && !document.querySelector("[data-chat-model]").dataset.effort'
}

# A start screen with Sonnet picked for this session before the first message.
_st_model-new-pick() {
  CS_SID=-
  if [[ $1 == release ]]; then return; fi
  CS_SID="$(_cs_sid model-menu)"
  _cs_open
  _cs_model_open
  _cs_ui key Escape
  _cs_new_session
  _cs_box
  _cs_ui click "$_CS_BOX"
  _cs_ui key alt+p
  _cs_ui until "$_cs_model_rows" --timeout 5
  _cs_model_to sonnet
  _cs_ui key Tab
  _cs_ui key Enter
  CS_SID=-
  CS_MARK='!!document.querySelector("[data-new-session]") && document.querySelector("[data-chat-model]")?.dataset.model === "sonnet-5-5"'
}

# The sandbox's settings.json holds `{` while Enter saves Sonnet: the save's notice. Release puts back what it found.
_st_model-save-failed() {
  CS_SID="$(_cs_sid model-save-failed)"
  local file="$PROOF_SANDBOX/settings.json" kept="$PROOF_SANDBOX/.model-save-failed.kept"
  if [[ $1 == release ]]; then
    if [[ -e "$kept" ]]; then mv "$kept" "$file"; else rm -f "$file"; fi
    return
  fi
  _cs_open
  _cs_model_open
  if [[ -e "$file" ]]; then cp -p "$file" "$kept"; fi
  printf '{' > "$file"
  _cs_model_to sonnet
  _cs_ui key Enter
  CS_MARK="$(_cs_refusal "couldn't save") && $(_cs_refusal 'Sonnet 5.5')"
}

_st_slash-refused() {
  CS_SID="$(_cs_sid slash-refused)"
  if [[ $1 == release ]]; then _cs_clear_box; return; fi
  _cs_open
  _cs_send '/help'
  CS_MARK="$(_cs_refusal '/help works only in the Terminal tab.') && $(_cs_box_is '/help')"
}

_st_slash-unknown() {
  CS_SID="$(_cs_sid slash-unknown)"
  if [[ $1 == release ]]; then _cs_clear_box; return; fi
  _cs_open
  _cs_slash_open
  _cs_ui type 'nope'
  _cs_ui key Enter
  CS_MARK="$(_cs_refusal "Claude doesn't list /nope here.") && $(_cs_box_is '/nope')"
}

# sessions/slash-tui.jsonl's session file, opened whole: the TUI's own command lines and outputs.
_st_slash-tui() {
  CS_SID="$(_cs_sid slash-tui)"
  [[ $1 == reach ]] || return 0
  if [[ -z "$(find "$PROOF_SANDBOX/projects" -name "$CS_SID.jsonl" 2>/dev/null)" ]]; then
    echo "state: slash-tui needs sessions/slash-tui.jsonl, which its fixture writes" >&2
    return 2
  fi
  _cs_open
  CS_MARK="$_cs_context_output_tui"
}
# The TUI's /context output, its ANSI text, drawn under its command turn.
_cs_context_output_tui='[...document.querySelectorAll("[data-chat-output]")].some((o) => o.closest("[data-msg-uuids]")?.innerText.includes("/context") && o.innerText.includes("Context usage"))'

_st_refused-command() {
  CS_SID="$(_cs_sid refused-command)"
  if [[ $1 == release ]]; then _cs_clear_box; return; fi
  _cs_open
  # The refusal of a reach before must go first, or this one's could not be told from it.
  _cs_ui until '!document.querySelector("[data-chat-refusal]")' --timeout 5
  _cs_send '/clear'
  CS_MARK='!!document.querySelector("[data-chat-refusal]")'
}

# A failure notice of `kind` holding `text` (errors' `data-chat-failure`).
_cs_failure() {
  printf '[...document.querySelectorAll(%s)].some((n) => n.innerText.includes(%s))' "$(_cs_js "[data-chat-failure=\"$1\"]")" "$(_cs_js "$2")"
}

_st_failed-turn() {
  CS_SID="$(_cs_sid failed-turn)"
  [[ $1 == reach ]] || return 0
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send 'fail please'
  CS_MARK="$_cs_idle_mark && $(_cs_more_rows "$rows") && $(_cs_shows 'API Error: 529') && $(_cs_failure other 'This reply failed.')"
}

# A turn that fails as `error KIND` (scripts/fake-claude), its notice of `kind` holding `text`.
_cs_failed() {
  [[ $1 == reach ]] || return 0
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send "error $2"
  CS_MARK="$_cs_idle_mark && $(_cs_more_rows "$rows") && $(_cs_failure "$3" "$4")"
}
_st_failed-server() { CS_SID="$(_cs_sid failed-server)"; _cs_failed "$1" server server 'so this reply failed'; }
_st_failed-limit() { CS_SID="$(_cs_sid failed-limit)"; _cs_failed "$1" limit limit "You've used your 5-hour limit. It resets"; }
_st_failed-limit-reset() { CS_SID="$(_cs_sid failed-limit-reset)"; _cs_failed "$1" limit-reset limit 'Your 5-hour limit reset'; }
_st_failed-auth() { CS_SID="$(_cs_sid failed-auth)"; _cs_failed "$1" auth auth "Claude wasn't signed in."; }
_st_failed-api-key() { CS_SID="$(_cs_sid failed-api-key)"; _cs_failed "$1" api-key account "Claude can't use this account right now."; }
_st_failed-too-long() { CS_SID="$(_cs_sid failed-too-long)"; _cs_failed "$1" too-long too-long 'more than the model can take at once'; }
_st_failed-refusal() { CS_SID="$(_cs_sid failed-refusal)"; _cs_failed "$1" refusal refusal 'safeguards ended this reply'; }

# A failed turn with a prompt queued behind it: Claude starts that one at once, and its reply settles.
_st_failed-queued() {
  CS_SID="$(_cs_sid failed-queued)"
  [[ $1 == reach ]] || return 0
  _cs_open
  _cs_send 'error server hold=queued'
  _cs_hold wait queued --session "$CS_SID" --timeout 30
  _cs_send_anyway 'after the failure'
  _cs_ui until "$(_cs_queued_row 'after the failure')" --timeout 15
  _cs_hold release queued --session "$CS_SID"
  CS_MARK="$_cs_idle_mark && $(_cs_settled 'Echo: after the failure')"
}

# Killed from outside mid-reply: the stand-in SIGKILLs itself with text streaming, its thinking block on file.
_st_killed() {
  CS_SID="$(_cs_sid killed)"
  [[ $1 == reach ]] || return 0
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send 'error killed'
  CS_MARK="$_cs_idle_mark && $(_cs_more_rows "$rows") && $(_cs_failure crash 'Claude stopped unexpectedly.')"
}

_st_retrying() {
  CS_SID="$(_cs_sid retrying)"
  _cs_turn "$1" 'retry please hold=retry' retry "$_cs_live_stop && $(_cs_live_prompt 'retry please')"
}

# A retry whose 3 s delay the row counts down; held on, it reads Retrying (attempt 1 of 10) once the delay is out.
_st_retrying-countdown() {
  CS_SID="$(_cs_sid retrying-countdown)"
  _cs_turn "$1" 'retry delay=3000 hold=retry' retry "$_cs_live_stop && $(_cs_live_prompt 'retry delay=3000')"
}

_st_turn-done() {
  CS_SID="$(_cs_sid turn-done)"
  [[ $1 == reach ]] || return 0
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send 'tools 2'
  CS_MARK="$_cs_idle_mark && $(_cs_more_rows "$rows") && $(_cs_settled 'The 2 files hold')"
}

_st_crashed() {
  CS_SID="$(_cs_sid crashed)"
  [[ $1 == reach ]] || return 0
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send 'crash now'
  CS_MARK="$(_cs_more_rows "$rows") && $(_cs_failure crash 'Claude stopped unexpectedly.') && $(_cs_failure crash 'crashed mid-turn') && $(_cs_painted '[data-chat-failure]')"
}

# @5 is the crash's first stream line: the prompt has started and is in the file, so only the queued one comes back.
_st_crashed-queued() {
  CS_SID="$(_cs_sid crashed-queued)"
  if [[ $1 == release ]]; then _cs_clear_box; return; fi
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send 'crash now hold=@5'
  _cs_hold wait @5 --session "$CS_SID" --timeout 30
  _cs_send_anyway 'queued before the crash'
  _cs_ui until "$(_cs_queued_row 'queued before the crash')" --timeout 15
  _cs_hold release @5 --session "$CS_SID"
  CS_MARK="$(_cs_more_rows "$rows") && $(_cs_failure crash 'Your queued message is back in the box') && $(_cs_failure crash 'crashed mid-turn') && $(_cs_box_is 'queued before the crash')"
}

_st_failed-to-start() {
  CS_SID="$(_cs_sid failed-to-start)"
  [[ $1 == reach ]] || return 0
  _cs_fresh_host
  _cs_open
  if [[ "$("$_CS_ROOT/scripts/ui" js "$(_cs_failure start 'failed to start on purpose')")" == true ]]; then
    echo "state: $CS_NAME: the session shows its last failure still; restart the copy to reach it again" >&2
    return 2
  fi
  _cs_hold set fail-start
  _cs_send 'start fails'
  CS_MARK="$(_cs_failure start "Claude couldn't start, so your message is back in the box.") && $(_cs_failure start 'failed to start on purpose')"
}

_st_compacting() {
  CS_SID="$(_cs_sid compacting)"
  _cs_turn "$1" 'compact hold=compact' compact "$_cs_live_stop"
}

_st_usage-warning() {
  CS_SID="$(_cs_sid usage-warning)"
  _cs_turn "$1" 'usage please hold=usage' usage "$(_cs_live_block 'usage check')"
}

# A chat host closing while its stand-in lingers: the Terminal tab waits for it, for as long as the copy's drain
# (AGENT_DRAIN, 5 s) or until the holder is released.
_st_closing() {
  CS_SID="$(_cs_sid closing)"
  if [[ $1 == release ]]; then
    _cs_hold release exit --session "$CS_SID" 2>/dev/null || true
    _cs_ui until "$(_cs_terminal_shows "fake-claude terminal: session $CS_SID")" --timeout 15
    _cs_ui click 'text=Manager'
    _cs_ui click 'text=Chat here instead'
    _cs_box
    return
  fi
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send 'linger please'
  _cs_ui until "$_cs_idle_mark && $(_cs_more_rows "$rows")" --timeout 15
  _cs_ui click 'text=Terminal'
  _cs_ui wait 'text=This session is live in chat in this window.' --timeout 5
  _cs_ui click 'text=Open here instead'
  CS_MARK="$(_cs_shows 'Waiting for the last')"
}

# --- Hosts ---

_st_hosted-terminal() {
  CS_SID="$(_cs_sid hosted-terminal)"
  if [[ $1 == release ]]; then
    _cs_ui click 'text=Chat here instead'
    _cs_box
    return
  fi
  _cs_open
  _cs_ui click 'text=Terminal'
  _cs_ui until "$(_cs_terminal_shows "fake-claude terminal: session $CS_SID")" --timeout 15
  _cs_ui click 'text=Manager'
  CS_MARK='!!document.querySelector("[data-chat-blocked]")'
}

_st_hosted-other-window() {
  CS_SID="$(_cs_sid hosted-other-window)"
  local w
  if [[ $1 == release ]]; then
    w="$(cat "$PROOF_SANDBOX/fake-claude/state-window" 2>/dev/null || true)"
    if [[ -n "$w" ]]; then _cs_ui -w "$w" key cmd+w; rm -f "$PROOF_SANDBOX/fake-claude/state-window"; fi
    _cs_open
    _cs_box
    return
  fi
  _cs_ui key cmd+n
  w="$("$_CS_ROOT/scripts/ui" windows | python3 -I -c 'import json, sys; print([w["label"] for w in json.load(sys.stdin) if w["label"] != "main"][-1])')"
  mkdir -p "$PROOF_SANDBOX/fake-claude"
  echo "$w" >"$PROOF_SANDBOX/fake-claude/state-window"
  _cs_ui -w "$w" wait 'text=Select a session to view' --timeout 15
  _cs_open "$CS_SID" "$w"
  local rows
  rows="$(_cs_rows "$w")"
  _cs_send 'hello from the other window' "$w"
  _cs_ui -w "$w" until "$_cs_idle_mark && $(_cs_more_rows "$rows")" --timeout 15
  _cs_open
  CS_MARK="$(_cs_shows 'This session is open in another window.')"
}

_st_terminal-of-chat() {
  CS_SID="$(_cs_sid terminal-of-chat)"
  if [[ $1 == release ]]; then
    _cs_ui click 'text=Manager'
    _cs_box
    return
  fi
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send 'hello there'
  _cs_ui until "$_cs_idle_mark && $(_cs_more_rows "$rows")" --timeout 15
  _cs_ui click 'text=Terminal'
  CS_MARK="$(_cs_shows 'This session is live in chat in this window.')"
}

_st_file-gone() {
  CS_SID="$(_cs_sid file-gone)"
  local kept="$PROOF_SANDBOX/fake-claude/file-gone.jsonl" file
  if [[ $1 == release ]]; then
    if [[ -f "$kept" ]]; then mv "$kept" "$(cat "$kept.from")"; rm -f "$kept.from"; fi
    return
  fi
  _cs_open
  _cs_box
  file="$(find "$PROOF_SANDBOX/projects" -name "$CS_SID.jsonl" | head -1)"
  mkdir -p "$PROOF_SANDBOX/fake-claude"
  echo "$file" >"$kept.from"
  mv "$file" "$kept"
  CS_MARK="!document.querySelector($(_cs_js "$(_cs_row "$CS_SID")")) && $(_cs_settled 'It browses and drives')"
}

_cs_reloaded() {
  if [[ $1 == release ]]; then
    if [[ $2 == ask ]]; then _cs_answer; else _cs_release_turn; fi
    return
  fi
  _cs_open
  if [[ $2 == ask ]]; then _cs_send 'ask me hold=ask'; else _cs_send 'write hold=text'; fi
  _cs_hold wait "$2" --session "$CS_SID" --timeout 30
  _cs_reload
  _cs_open
  CS_HOLD="$2"
}
_st_reloaded-mid-turn() {
  CS_SID="$(_cs_sid reloaded-mid-turn)"
  _cs_reloaded "$1" text
  # A reloaded page knows the turn runs but not what it streamed so far.
  CS_MARK='!!document.querySelector("[data-chat-stop]")'
}
_st_reloaded-question() {
  CS_SID="$(_cs_sid reloaded-question)"
  _cs_reloaded "$1" ask
  CS_MARK='!!document.querySelector("[data-chat-question]")'
}

# --- Several sessions ---

_st_other-session-streaming() {
  CS_SID="$(_cs_sid other-session-streaming)"
  if [[ $1 == release ]]; then
    _cs_release_turn_hold_only
    _cs_ui until "!($(_cs_running "$CS_SID"))" --timeout 15
    return
  fi
  _cs_open
  _cs_send 'write hold=text'
  _cs_hold wait text --session "$CS_SID" --timeout 30
  _cs_open "$(_cs_sid history)"
  CS_HOLD=text
  # The sidebar learns a session runs from the poller, every 3 s.
  CS_MARK="$(_cs_running "$CS_SID") && $(_cs_settled 'starts the hidden copy')"
}

_st_switched-back-mid-turn() {
  CS_SID="$(_cs_sid switched-back-mid-turn)"
  if [[ $1 == release ]]; then _cs_release_turn; return; fi
  _cs_open
  _cs_send 'write hold=text'
  _cs_hold wait text --session "$CS_SID" --timeout 30
  _cs_open "$(_cs_sid history)"
  _cs_ui until "$(_cs_settled 'starts the hidden copy')" --timeout 15
  _cs_open
  CS_HOLD=text
  CS_MARK="$(_cs_live_block 'Echo: w')"
}

# --- Long ---

_cs_long() {
  CS_SID="$(_cs_long_sid)"
  if [[ $1 == release ]]; then _cs_release_turn; return; fi
  _cs_open
  _cs_send 'write hold=text'
  CS_HOLD=text
  CS_MARK="$(_cs_live_block 'Echo: w')"
}
_st_long-streaming-bottom() {
  _cs_long "$1"
  [[ $1 == reach ]] || return 0
  CS_MARK="$CS_MARK && (() => { const s = document.querySelector($(_cs_js "$_CS_SCROLLER")); return s.scrollHeight - s.scrollTop - s.clientHeight < 4; })()"
}
_st_long-streaming-scrolled() {
  _cs_long "$1"
  [[ $1 == reach ]] || return 0
  _cs_hold wait text --session "$CS_SID" --timeout 30
  _cs_ui until "$CS_MARK" --timeout 15
  _cs_ui scroll "$_CS_SCROLLER" --by -3000
  CS_MARK="$CS_MARK && (() => { const s = document.querySelector($(_cs_js "$_CS_SCROLLER")); return s.scrollHeight - s.scrollTop - s.clientHeight > 1000; })()"
}

# --- Content ---

_st_paste-300-lines() {
  CS_SID="$(_cs_sid paste-300-lines)"
  local text
  text="$(seq -f 'pasted line %g' 300)"
  if [[ $1 == release ]]; then _cs_clear_box; return; fi
  _cs_open
  _cs_box
  _cs_ui paste "$_CS_BOX" --text "$text"
  CS_MARK="$(_cs_box_is "$text")"
}

_st_no-break-string() {
  CS_SID="$(_cs_sid no-break-string)"
  [[ $1 == reach ]] || return 0
  local word
  word="nobreak-$(printf 'abcdefghij%.0s' $(seq 60))"
  _cs_open
  local rows
  rows="$(_cs_rows)"
  _cs_send "$word"
  CS_MARK="$_cs_idle_mark && $(_cs_more_rows "$rows") && $(_cs_settled "Echo: $word")"
}

_st_ime-draft() {
  CS_SID="$(_cs_sid ime-draft)"
  if [[ $1 == release ]]; then _cs_clear_box; return; fi
  _cs_open
  _cs_box
  _cs_ui compose "$_CS_BOX" '日本語の下書き'
  CS_MARK="$(_cs_box_is '日本語の下書き')"
}

state_list() {
  printf '%s\n' history history-draft details-open recall new-session new-session-draft agy-session \
    starting thinking text-mid-sentence text-mid-code markdown input-bash input-edit input-write-300 tool-running \
    tools-three after-result reply-input-edit reply-table reply-settled reopened-real subagent-running background-idle \
    question-one question-several question-parts question-multi question-long-700 question-over-draft \
    permission-bash permission-edit permission-guarded permission-strict question-preview question-then-permission \
    queued-one queued-three queued-reloaded queued-reloaded-moving stopped-with-queued queue-taken-back \
    background-followup question-over-queue stopped-mid-text stopped-thinking stopped-mid-tool \
    local-command refused-command slash-menu slash-menu-filtered slash-ghost slash-menu-running slash-refused slash-unknown slash-tui \
    model-menu model-menu-session model-menu-max model-menu-more model-menu-running model-menu-question model-effortless \
    model-new-pick model-save-failed \
    failed-turn retrying retrying-countdown turn-done crashed crashed-queued failed-to-start compacting usage-warning \
    failed-server failed-limit failed-limit-reset failed-auth failed-api-key failed-too-long failed-refusal killed failed-queued \
    closing \
    hosted-terminal hosted-other-window terminal-of-chat file-gone reloaded-mid-turn reloaded-question \
    other-session-streaming switched-back-mid-turn \
    long-streaming-bottom long-streaming-scrolled \
    paste-300-lines no-break-string ime-draft
}

_cs_known() {
  if ! declare -F "_st_$1" >/dev/null; then
    echo "state: no state $1 (scripts/state list)" >&2
    return 2
  fi
  [[ -n "${PROOF_SANDBOX:-}" ]] || { echo "state: needs PROOF_SANDBOX, the copy's Claude sandbox" >&2; return 2; }
}

# Each runs in a bash of its own: errexit is ignored in a function called from `if` or `&&`, even in a subshell.
state_reach() { PROOF_SANDBOX="${PROOF_SANDBOX:-}" bash "$_CS_ROOT/scripts/chat-states.sh" reach "$1"; }
state_release() { PROOF_SANDBOX="${PROOF_SANDBOX:-}" bash "$_CS_ROOT/scripts/chat-states.sh" release "$1"; }
state_again() { PROOF_SANDBOX="${PROOF_SANDBOX:-}" bash "$_CS_ROOT/scripts/chat-states.sh" again "$1" >/dev/null; }
# State_again's states: a reach that only opens something, run again after a click elsewhere (pane's Settings) closed it.
_CS_AGAIN=" details-open "

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  set -euo pipefail
  CS_NAME="${2:-}" CS_SID="" CS_HOLD="" CS_MARK=""
  _cs_known "$CS_NAME"
  if [[ "$1" == again ]]; then
    [[ "$_CS_AGAIN" == *" $CS_NAME "* ]] || exit 0
    set -- reach
  fi
  "_st_$CS_NAME" "$1"
  if [[ "$1" == reach ]]; then
    if [[ -n "$CS_HOLD" ]]; then _cs_hold wait "$CS_HOLD" --session "$CS_SID" --timeout 30; fi
    _cs_ui until "$CS_MARK" --timeout 15
    echo "$CS_SID"
  fi
fi
