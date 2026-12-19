//! Synthetic lines for the edges no recording reaches: a block of a type ccm does not draw, a held line settled by the
//! next message, the result or the exit, unstreamed messages, how a result reads as a Stop or a failure, the answers to ccm's
//! own requests, a steer a cancelling stop gave back, and the activity row's retries and compaction.

use ccm_core::claude::Translator;
use ccm_core::driver::{DriverInput, Placement};
use ccm_core::store::{Generating, tool_summary};
use ccm_domain::backend::chat::{Applied, ChatEvent, PromptId, PromptStage, TurnFailure};
use ccm_domain::backend::transcript::{Block, TurnKind};
use ccm_domain::machines::host::{LiveTurn, ViewItem};
use serde_json::{Value, json};

use super::{parsed, recording, shape};
use crate::store;

/// A translator past its init burst (`ccm-1` initialize, `ccm-2` get_settings).
fn translator() -> Translator {
    let mut t = Translator::new(&recording("question").session(), None);
    t.start();
    t
}

/// Every event of `lines`, the activity row left out.
fn feed(t: &mut Translator, lines: &[Value]) -> Vec<ChatEvent> {
    let events = lines.iter().flat_map(|l| t.feed(&l.to_string(), 7).events);
    events.filter(|e| !matches!(e, ChatEvent::Activity { .. })).collect()
}

fn stream(event: Value) -> Value {
    json!({ "type": "stream_event", "parent_tool_use_id": null, "event": event })
}

fn message(id: &str) -> Value {
    stream(json!({ "type": "message_start", "message": { "id": id, "model": "m" } }))
}

fn block(index: u32, kind: &str) -> Value {
    stream(json!({ "type": "content_block_start", "index": index, "content_block": { "type": kind, "text": "" } }))
}

fn delta(index: u32, text: &str) -> Value {
    stream(json!({ "type": "content_block_delta", "index": index, "delta": { "type": "text_delta", "text": text } }))
}

fn stop(index: u32) -> Value {
    stream(json!({ "type": "content_block_stop", "index": index }))
}

fn line(uuid: &str, message_id: &str, kind: &str) -> Value {
    json!({ "type": "assistant", "parent_tool_use_id": null, "uuid": uuid,
        "message": { "id": message_id, "content": [{ "type": kind, "text": "x" }] } })
}

fn result(fields: Value) -> Value {
    let mut result = json!({ "type": "result", "subtype": "success", "is_error": false, "num_turns": 1 });
    for (key, value) in fields.as_object().into_iter().flatten() {
        result[key] = value.clone();
    }
    result
}

fn settled(message_id: &str, index: u32, uuid: &str) -> ChatEvent {
    ChatEvent::Settled { message_id: message_id.into(), index, uuid: uuid.into() }
}

fn block_stop(message_id: &str, index: u32) -> ChatEvent {
    ChatEvent::BlockStop { message_id: message_id.into(), index }
}

fn bash(index: u32, id: &str) -> Value {
    stream(json!({ "type": "content_block_start", "index": index,
        "content_block": { "type": "tool_use", "name": "Bash", "id": id, "input": {} } }))
}

fn input(index: u32, part: &str) -> Value {
    stream(json!({ "type": "content_block_delta", "index": index, "delta": { "type": "input_json_delta", "partial_json": part } }))
}

fn bash_line(id: &str, args: Value, n: u8) -> Value {
    let mut reply = store::reply("m", json!([{ "type": "tool_use", "name": "Bash", "id": id, "input": args }]));
    reply["uuid"] = json!(store::u(n));
    reply
}

#[test]
fn bash_has_the_files_input_at_the_first_completed_summary_and_hands_over_once() {
    let mut t = translator();
    let args = json!({ "command": "wc -l notes.txt", "description": "Count lines" });
    let assistant = bash_line("a", args.clone(), 2);
    let lines = [
        message("m"),
        bash(0, "a"),
        input(0, r#"{"command": "cd /work"#),
        input(0, ""),
        input(0, r#" && wc -l notes.txt", "description": "Count lines"}"#),
        assistant.clone(),
        stop(0),
    ];
    let mut live = LiveTurn::new();
    for event in feed(&mut t, &lines) {
        live.apply(&event);
        if event == block_stop("m", 0) {
            let call = &live.blocks()[0];
            assert_eq!(tool_summary("Bash", &call.text), "wc -l notes.txt", "publish the assistant input before BlockStop");
            assert_eq!(parsed(&call.text), args);
            assert!(call.uuid.is_none(), "the block stops before it settles");
        }
    }
    let [call] = live.blocks() else { panic!("one live call") };
    assert!(call.done && call.uuid == Some(store::u(2)));

    let (_tmp, root) = store::temp();
    let prompt = store::line(store::user("Count lines"), store::RICH_ID, 1, None, 0);
    let reply = store::line(assistant, store::RICH_ID, 2, Some(1), 1);
    store::write_session(&root, "-work", store::RICH_ID, &(prompt + &reply));
    let store = store::store(Some(&root), None);
    let file = store::file(&store::rows(&store), store::RICH_ID);
    let turns = store.open(&file, None, Generating::Draw).unwrap().transcript.turns;
    let TurnKind::Assistant { blocks, .. } = &turns[1].kind else { panic!("{turns:?}") };
    let [Block::ToolCall { input_json, summary, .. }] = blocks.as_slice() else { panic!("{blocks:?}") };
    assert_eq!(parsed(input_json), parsed(&call.text));
    assert_eq!(*summary, tool_summary("Bash", &call.text));
    assert!(matches!(live.view(&turns).as_slice(), [ViewItem::Turn(_), ViewItem::Turn(_)]), "no stale live row");
    assert!(live.hand_over(&turns) && live.blocks().is_empty());
}

#[test]
fn bash_without_an_assistant_uses_its_deltas_and_never_takes_the_next_calls_line() {
    let mut t = translator();
    let lines = [
        message("m"),
        bash(0, "a"),
        input(0, r#"{"command":"cd /work"#),
        input(0, r#" && pwd"}"#),
        stop(0),
        bash(1, "b"),
        input(1, r#"{"command":"cd /work && cd src && ls"}"#),
        bash_line("b", json!({ "command": "cd src && ls" }), 2),
        stop(1),
        stream(json!({"type": "message_stop"})),
    ];
    let mut live = LiveTurn::new();
    for event in feed(&mut t, &lines) {
        live.apply(&event);
    }
    let [a, b] = live.blocks() else { panic!("two live calls") };
    assert!(a.done && b.done);
    assert_eq!(tool_summary("Bash", &a.text), "cd /work && pwd");
    assert_eq!(a.uuid, None, "match assistant lines by tool id even across a missing line");
    assert_eq!(b.uuid, Some(store::u(2)));
    assert_eq!(tool_summary("Bash", &b.text), "cd src && ls", "keep a real directory change");
    for event in feed(&mut t, &[result(json!({}))]) {
        live.apply(&event);
    }
    assert_eq!(live.blocks().len(), 1);
    assert_eq!(live.blocks()[0].tool_id.as_deref(), Some("b"), "only the settled call survives");
}

#[test]
fn bash_publishes_each_input_on_its_assistant_line_even_when_the_stop_is_missing() {
    let mut t = translator();
    let lines = [
        message("m"),
        bash(0, "a"),
        input(0, r#"{"command":"cd /work"#),
        bash(1, "b"),
        input(1, r#"{"command":"cd src && ls"}"#),
        input(0, r#" && pwd"}"#),
    ];
    let mut live = LiveTurn::new();
    for event in feed(&mut t, &lines) {
        live.apply(&event);
    }
    assert_eq!(parsed(&live.blocks()[0].text)["command"], "cd /work && pwd", "stream the provisional input");
    assert_eq!(parsed(&live.blocks()[1].text)["command"], "cd src && ls");
    for (index, id, command, n) in [(1, "b", "cd src && ls", 3), (0, "a", "pwd", 2)] {
        let args = json!({ "command": command });
        for event in feed(&mut t, &[bash_line(id, args.clone(), n)]) {
            live.apply(&event);
        }
        assert_eq!(parsed(&live.blocks()[index].text), args, "match by tool id");
    }
    assert_eq!(feed(&mut t, &[stop(1)]), [block_stop("m", 1), settled("m", 1, &store::u(3))]);
    assert_eq!(t.finish(), [block_stop("m", 0), settled("m", 0, &store::u(2))]);
    assert!(t.finish().is_empty());
}

#[test]
fn bash_stopping_before_its_assistant_completes_once_with_the_recorded_command() {
    let mut t = translator();
    let lines = [
        message("m"),
        bash(0, "a"),
        input(0, r#"{"command":"cd /work && pwd"}"#),
        stop(0),
        bash_line("a", json!({ "command": "pwd" }), 2),
        stream(json!({"type": "message_stop"})),
    ];
    let mut live = LiveTurn::new();
    let mut summaries = Vec::new();
    for event in feed(&mut t, &lines) {
        live.apply(&event);
        if event == block_stop("m", 0) {
            summaries.push(tool_summary("Bash", &live.blocks()[0].text));
        }
    }
    assert_eq!(summaries, ["pwd"], "the first completed summary must use the late assistant input");
    assert_eq!(live.blocks()[0].uuid, Some(store::u(2)));
}

#[test]
fn a_block_ccm_does_not_draw_never_opens_and_the_next_settles_under_its_own_index() {
    let mut t = translator();
    let lines = [message("m1"), block(0, "server_tool_use"), delta(0, "q"), line("u0", "m1", "server_tool_use"), stop(0)];
    let events = feed(&mut t, &lines);
    assert_eq!(shape(&events), ["stream"], "{events:?}");
    let events = feed(&mut t, &[block(1, "text"), delta(1, "hi"), line("u1", "m1", "text"), stop(1)]);
    assert_eq!(shape(&events), ["start:1:Text", "stop:1", "settled:1"], "the line waits for its block's stop: {events:?}");
    assert_eq!(events[1], ChatEvent::Delta { message_id: "m1".into(), index: 1, text: "hi".into() });
}

#[test]
fn a_held_line_settles_when_the_next_message_starts_or_the_turn_ends() {
    let mut t = translator();
    feed(&mut t, &[message("m1"), block(0, "text"), delta(0, "cut")]);
    let events = feed(&mut t, &[line("u1", "m1", "text"), message("m2")]);
    assert_eq!(events[..2], [block_stop("m1", 0), settled("m1", 0, "u1")], "{events:?}");
    assert!(matches!(&events[2], ChatEvent::StreamStart { message_id, .. } if message_id == "m2"), "{events:?}");

    let events = feed(&mut t, &[block(0, "text"), line("u2", "m2", "text"), result(json!({}))]);
    let tail =
        [block_stop("m2", 0), settled("m2", 0, "u2"), ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None }];
    assert_eq!(events[1..], tail, "{events:?}");

    feed(&mut t, &[message("m3"), block(0, "text"), line("u3", "m3", "text")]);
    assert_eq!(t.finish(), [block_stop("m3", 0), settled("m3", 0, "u3")], "the exit settles a line Claude wrote");
    assert!(t.finish().is_empty());
}

#[test]
fn lines_of_a_message_never_streamed_settle_in_order() {
    let mut t = translator();
    let events = feed(&mut t, &[line("u1", "mX", "text"), line("u2", "mX", "tool_use")]);
    assert_eq!(events, [settled("mX", 0, "u1"), settled("mX", 1, "u2")]);
}

#[test]
fn a_result_is_a_stop_by_its_marker_or_its_terminal_reason_and_only_for_its_turn() {
    let mut t = translator();
    let stopped = ChatEvent::TurnEnded { ok: false, interrupted: true, local: false, text: None };
    let marker = |parent: Value| {
        json!({ "type": "user", "parent_tool_use_id": parent, "message": { "content": [
            { "type": "tool_result", "tool_use_id": "toolu_9", "is_error": true },
            { "type": "text", "text": "[Request interrupted by user]" }] } })
    };
    let aborted = result(json!({ "subtype": "error_during_execution", "is_error": true }));
    let events = feed(&mut t, &[marker(Value::Null), aborted.clone()]);
    assert_eq!(events, [ChatEvent::ToolDone { tool_id: "toolu_9".into(), is_error: true }, stopped.clone()]);
    let diagnostic = "[ede_diagnostic] result_type=user last_content_type=n/a stop_reason=null";
    let mut reason = result(json!({ "subtype": "error_during_execution", "is_error": true, "terminal_reason": "aborted_streaming",
        "stop_reason": null, "errors": [diagnostic] }));
    assert_eq!(feed(&mut t, std::slice::from_ref(&reason)), [stopped]);
    reason["terminal_reason"] = Value::Null;
    assert_eq!(
        shape(&feed(&mut t, &[reason])),
        ["failure:error_during_execution", "ended:ok=false,interrupted=false,local=false"],
        "the diagnostic alone cannot identify a Stop"
    );

    // A subagent's marker is not the main turn's, and the turn before's marker is spent.
    let mut failed = aborted;
    failed["errors"] = json!(["boom", "", "bang"]);
    let events = feed(&mut t, &[marker(json!("toolu_1")), failed]);
    let text = "boom\nbang".to_string();
    let failure = TurnFailure {
        kind: "error_during_execution".into(),
        status: None,
        message: text.clone(),
        resets_at: None,
        action_url: None,
        prompts: Vec::new(),
        texts: Vec::new(),
        stop_reason: None,
        limit: None,
    };
    assert_eq!(
        events,
        [ChatEvent::Failure { failure }, ChatEvent::TurnEnded { ok: false, interrupted: false, local: false, text: Some(text) }]
    );
}

#[test]
fn a_failed_result_alone_names_its_kind_in_the_synthetic_messages_words() {
    let mut t = translator();
    let kind = |t: &mut Translator, fields: Value| -> Vec<(String, Option<u16>)> {
        let events = feed(t, &[result(fields)]);
        events
            .iter()
            .filter_map(|e| if let ChatEvent::Failure { failure } = e { Some((failure.kind.clone(), failure.status)) } else { None })
            .collect()
    };
    let limited = json!({ "is_error": true, "api_error_status": 429, "api_error_type": "rate_limit_error",
        "api_error": "usage_limit_reached", "result": "limited", "user_message_uuids": ["p1"] });
    let events = feed(&mut t, &[result(limited)]);
    let Some(ChatEvent::Failure { failure }) = events.first() else { panic!("{events:?}") };
    assert_eq!(
        (failure.kind.as_str(), failure.message.as_str(), failure.prompts.clone()),
        ("rate_limit", "limited", vec![PromptId("p1".into())])
    );

    let synthetic = json!({ "type": "assistant", "parent_tool_use_id": null, "uuid": "e1", "is_api_error_message": true,
        "error": "server_error", "api_error_status": 500, "message": { "content": [{ "type": "text", "text": "API Error: 500" }] } });
    let events = feed(&mut t, &[synthetic, result(json!({ "is_error": true, "api_error_status": 500, "api_error_type": "api_error" }))]);
    assert_eq!(shape(&events), ["failure:server_error", "ended:ok=false,interrupted=false,local=false"], "one failure per turn");
    assert_eq!(
        kind(&mut t, json!({ "is_error": true, "api_error_status": 503 })),
        [("server_error".into(), Some(503))],
        "the next turn's own"
    );
    assert_eq!(kind(&mut t, json!({ "is_error": true, "api_error_type": "overloaded_error" })), [("server_error".into(), None)]);
    assert_eq!(kind(&mut t, json!({ "is_error": true, "api_error_status": 400 })), [("invalid_request".into(), Some(400))]);
    assert_eq!(kind(&mut t, json!({ "is_error": true, "subtype": "error_max_turns" })), [("error_max_turns".into(), None)]);
}

#[test]
fn a_failure_keeps_its_stop_reason_and_the_limit_it_hit() {
    let mut t = translator();
    let refused = json!({ "is_error": true, "stop_reason": "refusal", "result": "", "user_message_uuids": ["p1"] });
    let events = feed(&mut t, &[result(refused)]);
    let Some(ChatEvent::Failure { failure }) = events.first() else { panic!("{events:?}") };
    assert_eq!((failure.stop_reason.as_deref(), failure.limit.as_deref()), (Some("refusal"), None));
    let limit = json!({ "type": "assistant", "parent_tool_use_id": null, "uuid": "e2", "is_api_error_message": true,
        "error": "rate_limit", "api_error_status": 429, "message": { "stop_reason": "stop_sequence", "content": [] },
        "api_error_params": { "rate_limit_info": { "resetsAt": 1_795_672_800, "rateLimitType": "seven_day_opus" } } });
    let events = feed(&mut t, &[limit]);
    let Some(ChatEvent::Failure { failure }) = events.first() else { panic!("{events:?}") };
    assert_eq!((failure.stop_reason.as_deref(), failure.limit.as_deref()), (Some("stop_sequence"), Some("seven_day_opus")));
}

/// The `request_id` of the `n`-th control request `lines` write.
fn id(lines: &[String], n: usize) -> String {
    let requests = lines.iter().map(|l| parsed(l)).filter(|v| v["type"] == "control_request");
    let ids: Vec<String> = requests.filter_map(|v| v["request_id"].as_str().map(str::to_string)).collect();
    ids.get(n).cloned().unwrap_or_else(|| panic!("no request {n} in {lines:?}"))
}

fn answer(id: &str, body: Value) -> Value {
    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": body } })
}

fn refusal(id: &str, error: &str) -> Value {
    json!({ "type": "control_response", "response": { "subtype": "error", "request_id": id, "error": error } })
}

#[test]
fn the_answers_to_ccms_own_requests_say_what_changed() {
    let mut t = translator();
    let init = answer(
        "ccm-1",
        json!({ "claude_code_version": "2.1.332", "session_state": "running",
        "commands": [{ "name": "a", "description": "A", "argumentHint": "" }] }),
    );
    let events = feed(&mut t, &[init]);
    let Some(ChatEvent::Info { info }) = events.get(1) else { panic!("{events:?}") };
    assert_eq!(info.commands[0].argument_hint, None, "an empty hint is none");
    assert!(t.live() && t.run() == ccm_domain::backend::chat::RunState::Running, "initialize's state is the run");
    let changed = json!({ "type": "system", "subtype": "commands_changed",
        "commands": [{ "name": "b", "description": "B", "argumentHint": "<x>" }] });
    let events = feed(&mut t, &[changed]);
    let [ChatEvent::Info { info }] = events.as_slice() else { panic!("{events:?}") };
    assert_eq!((info.version.as_deref(), info.commands[0].name.as_str()), (Some("2.1.332"), "b"));
    assert_eq!(info.commands[0].argument_hint.as_deref(), Some("<x>"));

    let lines = t.input(DriverInput::SetModel { model: Some("opus".into()) }).unwrap_or_else(|e| panic!("{e}"));
    let refused = ChatEvent::Refused { what: "set model".into(), reason: "no such model".into() };
    let fed = t.feed(&refusal(&id(&lines, 0), "no such model").to_string(), 7);
    assert_eq!(fed.events, [refused]);
    let reread: Vec<Value> = fed.replies.iter().map(|r| parsed(r)).collect();
    assert_eq!(
        reread.iter().map(|r| r["request"].clone()).collect::<Vec<_>>(),
        [json!({ "subtype": "get_settings" })],
        "reads skipped meanwhile"
    );
    let lines = t.input(DriverInput::SetMode { mode: "plan".into() }).unwrap_or_else(|e| panic!("{e}"));
    let events = feed(&mut t, &[answer(&id(&lines, 0), json!({}))]);
    assert!(matches!(events.as_slice(), [ChatEvent::Settings(Applied { mode: Some(m), .. })] if m == "plan"), "{events:?}");

    // Claude's queued prompts wait in the client, which takes them back itself: no withdraw reaches Claude.
    assert!(t.input(DriverInput::Withdraw { prompt: PromptId("p1".into()) }).is_err());
}

/// An activity row's label and retry.
type Row = (Option<String>, Option<(u32, u32)>);

#[test]
fn the_activity_row_clears_a_retry_and_brackets_a_compaction() {
    let mut t = translator();
    let system = |fields: Value| {
        let mut line = json!({ "type": "system" });
        for (key, value) in fields.as_object().into_iter().flatten() {
            line[key] = value.clone();
        }
        line
    };
    let lines = [
        system(json!({ "subtype": "status", "status": "requesting" })),
        system(json!({ "subtype": "api_retry", "attempt": 1, "max_retries": 3 })),
        message("m1"),
        block(0, "text"),
        system(json!({ "subtype": "status", "status": "compacting" })),
        system(json!({ "subtype": "status", "status": null, "compact_result": "success" })),
    ];
    let rows: Vec<Row> = lines
        .iter()
        .flat_map(|l| t.feed(&l.to_string(), 7).events)
        .filter_map(|e| if let ChatEvent::Activity { activity } = e { Some((activity.label, activity.retry)) } else { None })
        .collect();
    let l = |s: &str| Some(s.to_string());
    assert_eq!(
        rows,
        [(l("requesting"), None), (l("retrying"), Some((1, 3))), (l("responding"), None), (l("compacting"), None), (None, None)]
    );
}

#[test]
fn a_retry_names_its_cause_and_when_it_goes_out_and_background_tasks_are_counted() {
    let mut t = translator();
    let system = |fields: Value| {
        let mut line = json!({ "type": "system" });
        for (key, value) in fields.as_object().into_iter().flatten() {
            line[key] = value.clone();
        }
        line.to_string()
    };
    let row = |t: &mut Translator, line: String, at: i64| {
        let events = t.feed(&line, at).events;
        let mut rows = events.into_iter().filter_map(|e| if let ChatEvent::Activity { activity } = e { Some(activity) } else { None });
        rows.next_back().unwrap_or_else(|| panic!("no row for {line}"))
    };
    row(&mut t, system(json!({ "subtype": "status", "status": "requesting" })), 100);
    let first = row(
        &mut t,
        system(json!({ "subtype": "api_retry", "attempt": 1, "max_retries": 10, "retry_delay_ms": 555, "error_status": 529 })),
        455,
    );
    assert_eq!(
        (first.retry, first.retry_cause.as_deref(), first.retry_at_ms, first.since_ms),
        (Some((1, 10)), Some("server"), Some(1_010), Some(455))
    );
    let second = row(&mut t, system(json!({ "subtype": "api_retry", "attempt": 2, "max_retries": 10, "retry_delay_ms": 1_033 })), 1_023);
    assert_eq!(
        (second.retry_cause.as_deref(), second.retry_at_ms, second.since_ms),
        (Some("unreachable"), Some(2_056), Some(1_023)),
        "a second attempt restarts its clock"
    );
    let limited = row(&mut t, system(json!({ "subtype": "api_retry", "attempt": 3, "error_status": 429 })), 3_000);
    assert_eq!(limited.retry_cause.as_deref(), Some("rate_limited"));
    let usage_limited = row(
        &mut t,
        system(
            json!({ "subtype": "api_retry", "attempt": 4, "usage_limit": { "rate_limit_type": "five_hour", "resets_at": 1_800_000_000 } }),
        ),
        3_050,
    );
    assert_eq!(usage_limited.retry_cause.as_deref(), Some("rate_limited"));
    let other = row(&mut t, system(json!({ "subtype": "api_retry", "attempt": 5, "error_status": 400 })), 3_100);
    assert_eq!(other.retry_cause.as_deref(), Some("other"));
    t.feed(&message("m1").to_string(), 3_420);
    let streaming = row(&mut t, block(0, "text").to_string(), 3_420);
    assert_eq!((streaming.retry, streaming.retry_cause, streaming.retry_at_ms), (None, None, None), "the stream clears the retry");
    let listed = json!([{ "task_id": "a", "task_type": "local_bash" }, { "task_id": "b", "task_type": "local_agent" }]);
    let tasks = row(&mut t, system(json!({ "subtype": "background_tasks_changed", "tasks": listed })), 3_500);
    assert_eq!(tasks.background, 2);
}

/// A live reply's head names the effort as its settled line will: the one the last settings read applied.
#[test]
fn a_message_carries_the_effort_the_last_settings_applied() {
    let mut t = translator();
    let effort_of = |events: Vec<ChatEvent>| match events.as_slice() {
        [ChatEvent::StreamStart { effort, .. }] => effort.clone(),
        other => panic!("{other:?}"),
    };
    feed(&mut t, &[answer("ccm-2", json!({ "applied": { "model": "m", "effort": "xhigh" } }))]);
    assert_eq!(effort_of(feed(&mut t, &[message("m1")])), Some("xhigh".into()));

    let lines = t.input(DriverInput::SetEffort { effort: Some("low".into()) }).unwrap_or_else(|e| panic!("{e}"));
    feed(&mut t, &[answer(&id(&lines, 1), json!({ "applied": { "model": "m", "effort": "low" } }))]);
    assert_eq!(effort_of(feed(&mut t, &[message("m2")])), Some("low".into()));

    let lines = t.input(DriverInput::SetEffort { effort: None }).unwrap_or_else(|e| panic!("{e}"));
    feed(&mut t, &[answer(&id(&lines, 1), json!({ "applied": { "model": "m", "effort": null } }))]);
    assert_eq!(effort_of(feed(&mut t, &[message("m3")])), None, "a model without effort names none");
}

fn lifecycle(uuid: &str, state: &str) -> Value {
    json!({ "type": "command_lifecycle", "command_uuid": uuid, "state": state })
}

/// Claude 2.1.346, live: a steer taken in at a tool's end, then an interrupt with `cancel_queued` before the model read
/// it. Claude says `cancelled` of the steer before the interrupt's answer, which lists it: the stop put it back unread,
/// so it is the box's again (`Steering`, then `Cancelled`). A taken steer cancelled with the turn's own end ran.
#[test]
fn a_taken_steer_a_cancelling_stop_put_back_is_reported_unread() {
    let mut t = translator();
    feed(&mut t, &[answer("ccm-1", json!({})), answer("ccm-2", json!({}))]);
    for steer in ["put-back", "ran"] {
        let input = DriverInput::Prompt { prompt: PromptId(steer.into()), text: steer.into(), images: Vec::new(), place: Placement::Steer };
        t.input(input).unwrap_or_else(|e| panic!("{e}"));
        feed(&mut t, &[lifecycle(steer, "queued"), lifecycle(steer, "started")]);
    }
    let stop = DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: true, hold_queue: true };
    let lines = t.input(stop).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(parsed(&lines[0])["request"]["cancel_queued"], json!(true));
    assert!(feed(&mut t, &[lifecycle("put-back", "cancelled")]).is_empty(), "held for the interrupt's answer");
    let staged = |id: &str, stage| ChatEvent::Prompt { prompt: PromptId(id.into()), stage };
    let answered = feed(&mut t, &[answer(&id(&lines, 0), json!({ "still_queued": [], "cancelled": ["put-back"] }))]);
    assert_eq!(answered, [staged("put-back", PromptStage::Steering), staged("put-back", PromptStage::Cancelled)]);
    assert_eq!(feed(&mut t, &[lifecycle("ran", "cancelled")]), [staged("ran", PromptStage::Cancelled)], "the turn's own");
}
