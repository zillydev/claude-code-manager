//! The sans-IO translator against scripted lines: what it writes and reports for each, with no process.

use ccm_core::agy::{Output, Translator};
use ccm_core::driver::{DriverError, DriverInput, Placement};
use ccm_domain::backend::chat::{Applied, ChatEvent, PromptId, PromptStage, RunState};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody, RequestCard, RequestSource};
use serde_json::{Value, json};

pub(super) fn parsed(lines: &[String]) -> Vec<Value> {
    lines.iter().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect()
}

pub(super) fn line(v: Value) -> String {
    v.to_string()
}

pub(super) fn prompt(id: &str, text: &str) -> DriverInput {
    DriverInput::Prompt { prompt: PromptId(id.into()), text: text.into(), images: Vec::new(), place: Placement::Turn }
}

/// A translator through the handshake, as agy `version` answers it: on model `m` at `high`.
pub(super) fn opened(version: &str) -> Translator {
    let dir = std::env::temp_dir();
    let mut t = Translator::new(super::spec(&dir, false));
    t.start();
    t.on_line(&line(json!({"jsonrpc": "2.0", "id": 1, "result": {"agentInfo": {"version": version}}})), 0);
    let modes = [json!({"id": "default"}), json!({"id": "plan"}), json!({"id": "yolo"})];
    let result = json!({"sessionId": "s-1", "modes": {"currentModeId": "default", "availableModes": modes},
        "models": {"currentModelId": "m-high", "availableModels": [{"modelId": "m-high", "name": "M (High)"}]}});
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 2, "result": result})), 0);
    assert!(out.events.iter().any(|e| matches!(e, ChatEvent::Info { .. })));
    assert!(t.live());
    t
}

pub(super) fn input(t: &mut Translator, input: DriverInput) -> Output {
    t.input(input, 0).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn the_handshake_never_offers_file_writes_and_resumes_without_replay() {
    let dir = std::env::temp_dir();
    let mut t = Translator::new(super::spec(&dir, true));
    let start = parsed(&t.start().lines);
    assert_eq!(start[0]["method"], "initialize");
    assert_eq!(start[0]["params"]["protocolVersion"], 1);
    assert_eq!(start[0]["params"]["clientCapabilities"]["fs"], json!({"readTextFile": false, "writeTextFile": false}));
    assert_eq!(start[0]["params"]["clientCapabilities"]["terminal"], false);
    assert_eq!(start[0]["params"]["clientCapabilities"]["elicitation"], json!({"form": {}}));
    // A prompt before the session opens waits for it.
    assert_eq!(input(&mut t, prompt("p1", "hi")), Output::default());
    let open = parsed(&t.on_line(&line(json!({"jsonrpc": "2.0", "id": 1, "result": {}})), 0).lines);
    assert_eq!(open[0]["method"], "session/resume");
    assert_eq!(open[0]["params"]["sessionId"], super::MINTED);
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": super::MINTED}})), 0);
    let sent = parsed(&out.lines);
    assert_eq!(sent[0]["method"], "session/prompt");
    assert_eq!(sent[0]["params"]["prompt"], json!([{"type": "text", "text": "hi"}]));
}

#[test]
fn cancel_waits_for_the_prompt_reply() {
    let mut t = opened("1.5.22");
    input(&mut t, prompt("p1", "hi"));
    let cancel =
        input(&mut t, DriverInput::Interrupt { for_prompts: vec![PromptId("p1".into())], cancel_steers: false, hold_queue: false });
    assert_eq!(parsed(&cancel.lines), [json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s-1"}})]);
    assert!(cancel.events.is_empty(), "the turn goes on until the prompt replies: {:?}", cancel.events);
    assert!(t.in_turn());
    let late = t.on_line(&line(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "1\n2"}}}})), 0);
    assert!(late.events.iter().any(|e| matches!(e, ChatEvent::Delta { .. })), "updates still belong to the turn");
    let end = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "cancelled"}})), 0);
    assert!(end.events.contains(&ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text: Some("1\n2".into()) }));
    assert!(end.events.contains(&ChatEvent::Prompt { prompt: PromptId("p1".into()), stage: PromptStage::Cancelled }));
    assert!(!t.in_turn());
}

#[test]
fn a_steer_needs_agy_1_5_and_replies_can_come_in_any_order() {
    let mut old = opened("1.4.9");
    input(&mut old, prompt("p1", "hi"));
    assert!(matches!(old.input(prompt("p2", "more"), 0), Err(DriverError::Unsupported(_))));

    let mut t = opened("1.5.0");
    input(&mut t, prompt("p1", "hi"));
    let steer = input(&mut t, prompt("p2", "more"));
    assert_eq!(
        steer.events,
        [ChatEvent::Prompt { prompt: PromptId("p2".into()), stage: PromptStage::Steering }],
        "agy holds a steer until its next model call: only its user step takes it in (reconcile)"
    );
    // The newer prompt answers first here; the turn ends only with the last reply.
    let first = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 4, "result": {"stopReason": "end_turn"}})), 0);
    assert!(!first.events.iter().any(|e| matches!(e, ChatEvent::TurnEnded { .. })));
    let last = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}})), 0);
    assert_eq!(last.events.iter().filter(|e| matches!(e, ChatEvent::TurnEnded { ok: true, .. })).count(), 1);
}

fn chunk(text: &str) -> String {
    update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}))
}

/// The stream's text blocks as `(index, text)`, in order.
fn texts(events: &[ChatEvent]) -> Vec<(u32, String)> {
    let mut out: Vec<(u32, String)> = Vec::new();
    for e in events {
        match e {
            ChatEvent::BlockStart { index, .. } => out.push((*index, String::new())),
            ChatEvent::Delta { index, text, .. } => {
                if let Some(b) = out.iter_mut().find(|(i, _)| i == index) {
                    b.1.push_str(text);
                }
            }
            _ => {}
        }
    }
    out
}

/// As agy 1.5.27 does: the steered-over RPC hands over at once, the rest of the reply streams, its model call ends with
/// `usage_update`, and only then is the steer answered, in a block of its own.
#[test]
fn a_steers_reply_opens_a_block_after_the_reply_it_steered_ends() {
    let mut t = opened("1.5.27");
    input(&mut t, prompt("p1", "count"));
    let mut events = t.on_line(&chunk("1\n2\n"), 0).events;
    input(&mut t, prompt("p2", "stop counting"));
    for l in [
        line(json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}})),
        chunk("3\n4"),
        update(json!({"sessionUpdate": "usage_update", "used": 9776, "size": 1048576})),
        chunk("\n\nsteered"),
    ] {
        events.extend(t.on_line(&l, 0).events);
    }
    assert!(t.in_turn(), "the handoff reply is no turn's end");
    assert!(!events.iter().any(|e| matches!(e, ChatEvent::Prompt { .. } | ChatEvent::TurnEnded { .. })), "{events:#?}");
    assert_eq!(texts(&events), [(0, "1\n2\n3\n4".to_owned()), (1, "\n\nsteered".to_owned())]);
    let end = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 4, "result": {"stopReason": "end_turn"}})), 0);
    let completed = |p: &str| ChatEvent::Prompt { prompt: PromptId(p.into()), stage: PromptStage::Completed };
    assert!(end.events.contains(&completed("p1")) && end.events.contains(&completed("p2")), "{:#?}", end.events);

    // A steer sent right after a model call ended (nothing streamed since) still gets a block of its own.
    let mut t = opened("1.5.27");
    input(&mut t, prompt("p1", "count"));
    let mut events = t.on_line(&chunk("1\n2"), 0).events;
    events.extend(t.on_line(&update(json!({"sessionUpdate": "usage_update", "used": 9776, "size": 1048576})), 0).events);
    events.extend(input(&mut t, prompt("p2", "stop counting")).events);
    events.extend(t.on_line(&line(json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}})), 0).events);
    events.extend(t.on_line(&chunk("steered"), 0).events);
    assert_eq!(texts(&events), [(0, "1\n2".to_owned()), (1, "steered".to_owned())]);

    // With no steer, a model call's end leaves the block open.
    let mut t = opened("1.5.27");
    input(&mut t, prompt("p1", "count"));
    let mut events = t.on_line(&chunk("1"), 0).events;
    events.extend(t.on_line(&update(json!({"sessionUpdate": "usage_update", "used": 1, "size": 2})), 0).events);
    events.extend(t.on_line(&chunk("2"), 0).events);
    assert_eq!(texts(&events), [(0, "12".to_owned())]);
}

/// agy refuses a steer while the turn waits on a card (-32603 "Can't add this prompt …"): it goes back, and the turn
/// runs on under its own prompt.
#[test]
fn a_steer_agy_refuses_goes_back_and_leaves_the_turn_running() {
    let mut t = opened("1.5.27");
    input(&mut t, prompt("p1", "sleep"));
    input(&mut t, prompt("p2", "also"));
    let refused = "Can't add this prompt to session s-1: the running prompt is waiting for a permission or question answer";
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 4, "error": {"code": -32603, "message": refused}})), 0);
    assert!(out.events.contains(&ChatEvent::Prompt { prompt: PromptId("p2".into()), stage: PromptStage::Cancelled }));
    assert!(out.events.iter().any(|e| matches!(e, ChatEvent::Refused { reason, .. } if reason.contains("Can't add this prompt"))));
    assert!(t.in_turn() && !out.events.iter().any(|e| matches!(e, ChatEvent::TurnEnded { .. } | ChatEvent::Failure { .. })));
    let end = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}})), 0);
    let stages: Vec<&ChatEvent> = end.events.iter().filter(|e| matches!(e, ChatEvent::Prompt { .. })).collect();
    assert_eq!(stages, [&ChatEvent::Prompt { prompt: PromptId("p1".into()), stage: PromptStage::Completed }]);
}

#[test]
fn refusal_is_quota_and_an_rpc_error_fails_the_turn() {
    let mut t = opened("1.5.22");
    input(&mut t, prompt("p1", "hi"));
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "refusal"}})), 0);
    assert!(out.events.iter().any(
        |e| matches!(e, ChatEvent::Failure { failure } if failure.kind == "quota_exhausted" && failure.prompts == [PromptId("p1".into())]
            && failure.stop_reason.as_deref() == Some("refusal"))
    ));
    assert!(out.events.iter().any(|e| matches!(e, ChatEvent::TurnEnded { ok: false, interrupted: false, .. })));
    input(&mut t, prompt("p2", "hi"));
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 4, "error": {"code": -32603, "message": "boom"}})), 0);
    assert!(out.events.iter().any(|e| matches!(e, ChatEvent::Failure { failure } if failure.message.contains("boom"))));
}

#[test]
fn modes_are_set_only_when_advertised_and_never_yolo() {
    let mut t = opened("1.5.22");
    for mode in ["yolo", "auto_edit", "auto"] {
        assert!(matches!(t.input(DriverInput::SetMode { mode: mode.into() }, 0), Err(DriverError::Unsupported(_))), "{mode}");
    }
    let set = parsed(&input(&mut t, DriverInput::SetMode { mode: "plan".into() }).lines);
    assert_eq!(set[0]["method"], "session/set_mode");
    let model = parsed(&input(&mut t, DriverInput::SetModel { model: Some("n".into()) }).lines);
    assert_eq!(model[0]["params"], json!({"sessionId": "s-1", "configId": "model", "value": "n"}));
    // The replies arrive out of order; each settles its own request.
    let options = json!([{"id": "model", "currentValue": "n"}, {"id": "thought_level", "currentValue": "high"}]);
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 4, "result": {"configOptions": options}})), 0);
    assert!(out.events.contains(&ChatEvent::Settings(Applied {
        model: Some("n".into()),
        effort: Some("high".into()),
        mode: Some("default".into()),
        ultracode: None,
        fast: None
    })));
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 3, "result": {}})), 0);
    assert!(out.events.contains(&ChatEvent::Settings(Applied {
        model: Some("n".into()),
        effort: Some("high".into()),
        mode: Some("plan".into()),
        ultracode: None,
        fast: None
    })));
}

#[test]
fn agent_requests_for_files_or_terminals_are_refused() {
    let mut t = opened("1.5.22");
    for (id, method) in [(json!(7), "fs/read_text_file"), (json!("8"), "fs/write_text_file"), (json!("9"), "terminal/create")] {
        let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": {}})), 0);
        let reply = parsed(&out.lines);
        assert_eq!((&reply[0]["id"], &reply[0]["error"]["code"]), (&id, &json!(-32601)), "{method}");
        assert!(out.events.is_empty());
    }
}

/// A permission on an `interaction_` tool call is agy asking a question: one single choice, answered with the option
/// picked, never permitted.
#[test]
fn an_interaction_permission_is_a_single_choice_question() {
    let mut t = opened("1.5.22");
    input(&mut t, prompt("p1", "ask"));
    let options = [
        json!({"optionId": "opt_red", "name": "Red", "kind": "allow_once"}),
        json!({"optionId": "opt_blue", "name": "Blue", "kind": "allow_once"}),
    ];
    let call = json!({"toolCallId": "interaction_1", "title": "Which color do you prefer?", "status": "pending"});
    let params = json!({"sessionId": "s-1", "toolCall": call, "options": options});
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": "1", "method": "session/request_permission", "params": params})), 0);
    let card = out.events.iter().find_map(|e| if let ChatEvent::Request { card } = e { Some(card.clone()) } else { None });
    let Some(card) = card else { panic!("{:?}", out.events) };
    assert_eq!(card.source, RequestSource::AgyInteraction);
    assert!(!card.detached);
    let RequestBody::Questions { questions } = &card.body else { panic!("{card:?}") };
    let q = &questions[0];
    assert_eq!((q.key.as_str(), q.text.as_str(), q.multi_select), ("interaction_1", "Which color do you prefer?", false));
    let labels: Vec<_> = q.options.iter().map(|o| (o.value.as_str(), o.label.as_str())).collect();
    assert_eq!(labels, [("opt_red", "Red"), ("opt_blue", "Blue")]);
    let answer =
        RequestAnswer::Answers { answers: vec![("interaction_1".into(), Answer { chosen: vec!["opt_blue".into()], typed: None })] };
    let reply = parsed(&input(&mut t, DriverInput::Answer { card, answer }).lines);
    assert_eq!((&reply[0]["id"], &reply[0]["result"]), (&json!("1"), &json!({"outcome": {"outcome": "selected", "optionId": "opt_blue"}})));
}

/// A session agy cannot open (a resume of one it never wrote) fails the start, which ends the host.
#[test]
fn a_session_agy_cannot_open_fails_the_start() {
    let mut t = Translator::new(super::spec(&std::env::temp_dir(), true));
    t.start();
    let opened = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 1, "result": {"agentInfo": {"version": "1.5.22"}}})), 0);
    let resume = parsed(&opened.lines);
    assert_eq!(
        (&resume[0]["method"], &resume[0]["params"]["sessionId"]),
        (&json!("session/resume"), &json!(super::MINTED)),
        "never session/load"
    );
    let error = json!({"code": -32603, "message": "Failed to read session; retry, or load it with session/load"});
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 2, "error": error})), 0);
    assert!(out.fail_start);
    let failure = out.events.iter().find_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure) } else { None });
    assert!(failure.is_some_and(|f| f.kind == "session_start" && f.message.starts_with("Failed to read")), "{:?}", out.events);
}

#[test]
fn an_ask_with_no_prompt_in_flight_is_detached_work() {
    let mut t = opened("1.5.22");
    let params = json!({"sessionId": "s-1", "toolCall": {"toolCallId": "call_9", "title": "rm x"},
        "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}]});
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": "1", "method": "session/request_permission", "params": params})), 0);
    assert_eq!(out.events[0], ChatEvent::Detached { active: true });
    assert!(out.events.iter().any(|e| matches!(e, ChatEvent::Request { .. })));
    assert!(out.events.contains(&ChatEvent::Run { run: RunState::RequiresAction }));
    let usage = json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "usage_update", "used": 5}}});
    assert!(t.on_line(&line(usage), 0).events.contains(&ChatEvent::Detached { active: false }));
}

#[test]
fn form_fields_in_lexical_order_become_numbered_questions() {
    let mut t = opened("1.5.22");
    let field = |title: &str| json!({"type": "string", "title": title, "oneOf": [{"const": "1", "title": "A"}]});
    let mut props = serde_json::Map::new();
    for key in ["q1", "q10", "q10_other", "q1_other", "q2", "q9"] {
        props.insert(key.into(), if key.ends_with("_other") { json!({"type": "string", "title": "Other"}) } else { field(key) });
    }
    let params = json!({"mode": "form", "requestedSchema": {"type": "object", "properties": props}});
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": "5", "method": "elicitation/create", "params": params})), 0);
    let Some(ChatEvent::Request { card }) = out.events.iter().find(|e| matches!(e, ChatEvent::Request { .. })) else { panic!() };
    let RequestBody::Questions { questions } = &card.body else { panic!() };
    let keys: Vec<_> = questions.iter().map(|q| (q.key.as_str(), q.other.as_deref())).collect();
    assert_eq!(keys, [("q1", Some("q1_other")), ("q2", None), ("q9", None), ("q10", Some("q10_other"))]);
    let decline = input(
        &mut t,
        DriverInput::Answer {
            card: card.clone(),
            answer: ccm_domain::backend::request::RequestAnswer::Dismiss { reason: None, interrupt: false },
        },
    );
    assert_eq!(parsed(&decline.lines)[0]["result"], json!({"action": "decline"}));
}

/// Forms no recording reaches: a field with no choices takes typed text under its own key, a lone `qN_other` is a
/// question of its own, and a form with no `qN` field is declined rather than shown as an empty card.
#[test]
fn a_text_only_field_is_answered_by_typing_and_an_empty_form_is_declined() {
    let mut t = opened("1.5.22");
    let props = json!({"q1": {"type": "string", "title": "Name?"}, "q3_other": {"type": "string", "title": "Other", "description": "Say"}});
    let params = json!({"mode": "form", "requestedSchema": {"type": "object", "properties": props}});
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": "6", "method": "elicitation/create", "params": params})), 0);
    let Some(ChatEvent::Request { card }) = out.events.iter().find(|e| matches!(e, ChatEvent::Request { .. })) else { panic!() };
    let RequestBody::Questions { questions } = &card.body else { panic!() };
    let shape: Vec<_> = questions.iter().map(|q| (q.key.as_str(), q.text.as_str(), q.other.as_deref())).collect();
    assert_eq!(shape, [("q1", "Name?", Some("q1")), ("q3_other", "Other", Some("q3_other"))]);
    let typed = |text: &str| Answer { chosen: Vec::new(), typed: Some(text.into()) };
    let answers = vec![("q1".to_string(), typed(" Ada ")), ("q3_other".to_string(), typed("more"))];
    let sent = input(&mut t, DriverInput::Answer { card: card.clone(), answer: RequestAnswer::Answers { answers } });
    assert_eq!(parsed(&sent.lines)[0]["result"], json!({"action": "accept", "content": {"q1": "Ada", "q3_other": "more"}}));

    let params = json!({"mode": "form", "requestedSchema": {"type": "object", "properties": {"name": {"type": "string"}}}});
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": "7", "method": "elicitation/create", "params": params})), 0);
    assert!(out.events.is_empty(), "{:?}", out.events);
    assert_eq!(parsed(&out.lines), [json!({"jsonrpc": "2.0", "id": "7", "result": {"action": "decline"}})]);
}

fn update(update: Value) -> String {
    line(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s-1", "update": update}}))
}

fn detached_card_after_turn() -> (Translator, RequestCard) {
    let mut t = opened("1.5.22");
    let bg = t.on_line(&update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "bg"}})), 0);
    assert_eq!(bg.events[0], ChatEvent::Detached { active: true });
    let params = json!({"toolCall": {"toolCallId": "call_9", "title": "rm x"}, "options": [{"optionId": "allow", "kind": "allow_once"}]});
    let ask = t.on_line(&line(json!({"jsonrpc": "2.0", "id": "1", "method": "session/request_permission", "params": params})), 0);
    let Some(ChatEvent::Request { card }) = ask.events.iter().find(|e| matches!(e, ChatEvent::Request { .. })).cloned() else { panic!() };
    assert!(card.detached, "the host must know which asks survive the next turn");
    // A prompt takes over from the detached stretch, in a message of its own.
    let start = input(&mut t, prompt("p1", "hi"));
    assert!(start.events.contains(&ChatEvent::Detached { active: false }), "{:?}", start.events);
    assert!(start.events.iter().any(|e| matches!(e, ChatEvent::BlockStop { .. })), "the detached message's block is closed");
    let turn = t.on_line(&update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "t"}})), 0);
    assert!(turn.events.iter().any(|e| matches!(e, ChatEvent::StreamStart { prompts, .. } if *prompts == [PromptId("p1".into())])));
    let end = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}})), 0);
    assert!(!end.events.iter().any(|e| matches!(e, ChatEvent::RequestCancelled { .. })), "{:?}", end.events);
    assert_eq!(end.events.last(), Some(&ChatEvent::Detached { active: true }));
    (t, card)
}

#[test]
fn a_detached_card_outlives_the_next_turn_and_its_answer_leaves_the_run_idle() {
    let (mut t, card) = detached_card_after_turn();
    let answered = input(&mut t, DriverInput::Answer { card, answer: RequestAnswer::Permit { option: "allow".into(), reason: None } });
    assert_eq!(parsed(&answered.lines)[0]["result"], json!({"outcome": {"outcome": "selected", "optionId": "allow"}}));
    assert_eq!(answered.events.last(), Some(&ChatEvent::Run { run: RunState::Idle }));
}

#[test]
fn stop_cancels_a_detached_card_after_the_next_turn_ends() {
    let (mut t, card) = detached_card_after_turn();
    let stop = input(&mut t, DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    let lines = parsed(&stop.lines);
    assert_eq!(lines[0]["method"], "session/cancel");
    assert_eq!(lines[0]["params"]["sessionId"], "s-1");
    assert_eq!(lines[1]["id"], card.id);
    assert_eq!(stop.events, [ChatEvent::RequestCancelled { request: card.id }, ChatEvent::Run { run: RunState::Idle }]);
}

#[test]
fn stop_over_an_open_form_cancels_it_and_the_turn_runs_on() {
    let mut t = opened("1.5.22");
    input(&mut t, prompt("p1", "hi"));
    let params = json!({"mode": "form", "requestedSchema": {"type": "object", "properties": {"q1": {"type": "string", "title": "Why?"}}}});
    t.on_line(&line(json!({"jsonrpc": "2.0", "id": "2", "method": "elicitation/create", "params": params})), 0);
    let stop = input(&mut t, DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    let lines = parsed(&stop.lines);
    assert_eq!(lines[0]["method"], "session/cancel");
    assert_eq!((&lines[1]["id"], &lines[1]["result"]), (&json!("2"), &json!({"action": "cancel"})));
    assert_eq!(stop.events, [ChatEvent::RequestCancelled { request: "2".into() }, ChatEvent::Run { run: RunState::Running }]);
}

/// A tool call's notification as agy 1.5.22 sends it, with whatever input it names.
fn tool(kind: &str, id: &str, status: &str, input: Option<Value>) -> String {
    let mut call = json!({"sessionUpdate": kind, "toolCallId": id, "name": "manage_task", "title": "Run manage_task", "kind": "other", "status": status});
    if let Some(input) = input {
        call["rawInput"] = input;
    }
    update(call)
}

/// The block events an output carries, with their message ids dropped: `(event, index, text)`.
fn blocks(out: &Output) -> Vec<(&'static str, u32, String)> {
    out.events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::BlockStart { index, tool_id, .. } => Some(("start", *index, tool_id.clone().unwrap_or_default())),
            ChatEvent::Delta { index, text, .. } => Some(("delta", *index, text.clone())),
            ChatEvent::BlockStop { index, .. } => Some(("stop", *index, String::new())),
            ChatEvent::ToolDone { tool_id, .. } => Some(("done", 0, tool_id.clone())),
            _ => None,
        })
        .collect()
}

fn delta(index: u32, input: &Value) -> (&'static str, u32, String) {
    ("delta", index, input.to_string())
}

#[test]
fn a_tool_calls_raw_input_streams_into_its_block_before_it_stops() {
    let mut t = opened("1.5.22");
    input(&mut t, prompt("p1", "hi"));
    let args = json!({"Action": "status", "TaskId": "task-3"});
    let call = t.on_line(&tool("tool_call", "call_1", "in_progress", Some(args.clone())), 0);
    assert_eq!(blocks(&call), [("start", 0, "call_1".into()), delta(0, &args), ("stop", 0, String::new())]);
    assert!(call.events.iter().any(|e| matches!(e, ChatEvent::BlockStart { tool_name: Some(n), .. } if n == "manage_task")));
    assert_eq!(ccm_core::store::tool_summary("manage_task", &args.to_string()), "status · task-3");
    // agy repeats the input on every update; the stopped block takes it once.
    let done = t.on_line(&tool("tool_call_update", "call_1", "completed", Some(args)), 0);
    assert_eq!(blocks(&done), [("done", 0, "call_1".into())]);
}

#[test]
fn agys_args_stand_in_for_a_missing_raw_input() {
    let mut t = opened("1.5.22");
    input(&mut t, prompt("p1", "hi"));
    let args = json!({"CommandLine": "echo hi"});
    let call = t.on_line(&update(json!({"sessionUpdate": "tool_call", "toolCallId": "call_1", "name": "run_command", "args": args})), 0);
    assert_eq!(blocks(&call), [("start", 0, "call_1".into()), delta(0, &args), ("stop", 0, String::new())]);
}

#[test]
fn raw_input_a_later_update_brings_fills_the_open_call() {
    let mut t = opened("1.5.22");
    input(&mut t, prompt("p1", "hi"));
    let call = t.on_line(&tool("tool_call", "call_1", "pending", None), 0);
    assert_eq!(blocks(&call), [("start", 0, "call_1".into())]);
    let args = json!({"Action": "list"});
    let filled = t.on_line(&tool("tool_call_update", "call_1", "in_progress", Some(args.clone())), 0);
    assert_eq!(blocks(&filled), [delta(0, &args), ("stop", 0, String::new())]);
    let done = t.on_line(&tool("tool_call_update", "call_1", "completed", None), 0);
    assert_eq!(blocks(&done), [("done", 0, "call_1".into())]);
}

#[test]
fn a_call_that_never_names_its_input_stops_at_its_status_or_the_turns_end() {
    let mut t = opened("1.5.22");
    input(&mut t, prompt("p1", "hi"));
    t.on_line(&tool("tool_call", "call_1", "pending", None), 0);
    let done = t.on_line(&tool("tool_call_update", "call_1", "completed", None), 0);
    assert_eq!(blocks(&done), [("stop", 0, String::new()), ("done", 0, "call_1".into())]);
    t.on_line(&tool("tool_call", "call_2", "pending", None), 0);
    let end = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}})), 0);
    assert_eq!(blocks(&end), [("stop", 1, String::new())]);
    let stop = end.events.iter().position(|e| matches!(e, ChatEvent::BlockStop { .. }));
    let ended = end.events.iter().position(|e| matches!(e, ChatEvent::TurnEnded { .. }));
    assert!(stop < ended, "{:?}", end.events);
}

/// The live reply's head names the base model and its thinking level apart, as the step's header settles them (agy's
/// `currentModelId` is `m-high`).
#[test]
fn a_live_message_names_its_model_and_effort_apart() {
    let mut t = opened("1.5.22");
    input(&mut t, prompt("p1", "hi"));
    let out = t.on_line(&update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "t"}})), 0);
    let start = out.events.iter().find_map(|e| match e {
        ChatEvent::StreamStart { model, effort, .. } => Some((model.clone(), effort.clone())),
        _ => None,
    });
    assert_eq!(start, Some((Some("m".into()), Some("high".into()))), "{:?}", out.events);
}

#[test]
fn the_context_size_agy_reports_is_never_the_activity_token_count() {
    let mut t = opened("1.5.22");
    input(&mut t, prompt("p1", "hi"));
    let update = |u: Value| line(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": u}}));
    t.on_line(&update(json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "hm"}})), 0);
    let out = t.on_line(&update(json!({"sessionUpdate": "usage_update", "used": 380_573, "size": 1_048_576})), 0);
    let activity = out.events.iter().find_map(|e| match e {
        ChatEvent::Activity { activity } => Some(activity),
        _ => None,
    });
    let Some(activity) = activity else { panic!("a usage update mid-turn refreshes the activity: {:?}", out.events) };
    assert_eq!(activity.label.as_deref(), Some("requesting"), "the call that thought ended: the row waits on the next");
    assert_eq!(activity.tokens, None, "`used` is the whole context window, which the composer already shows");
}

/// The default model the `Info` of a conversation opened with `models` names; `resume` resumes it.
fn default_named(resume: bool, models: Value) -> Option<String> {
    let dir = std::env::temp_dir();
    let mut t = Translator::new(super::spec(&dir, resume));
    t.start();
    t.on_line(&line(json!({"jsonrpc": "2.0", "id": 1, "result": {}})), 0);
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": super::MINTED, "models": models}})), 0);
    let info = out.events.iter().find_map(|e| if let ChatEvent::Info { info } = e { Some(info.clone()) } else { None });
    info.unwrap_or_else(|| panic!("no info: {:?}", out.events)).default_model
}

#[test]
fn a_new_conversation_names_agys_default_model_and_a_resumed_one_does_not() {
    let listed = [json!({"modelId": "gemini-4-neon-medium", "name": "Gemini 4 Neon (Medium)"})];
    let models = json!({"currentModelId": "gemini-4-neon-medium", "availableModels": listed});
    assert_eq!(default_named(false, models.clone()).as_deref(), Some("gemini-4-neon"), "session/new answers before any pick");
    assert_eq!(default_named(true, models), None, "a resumed conversation's model is its own");
}

/// The labels the activity rows in `out` name, in order.
fn labels(out: &Output) -> Vec<Option<String>> {
    out.events.iter().filter_map(|e| if let ChatEvent::Activity { activity } = e { Some(activity.label.clone()) } else { None }).collect()
}

/// A call that ended reads as waiting for the next (so an open turn's background wait can say so); the last tool call
/// completing reads so too, and the next chunk names the stream again though its block never closed.
#[test]
fn an_ended_call_and_a_finished_tool_read_as_waiting_until_the_stream_resumes() {
    let mut t = opened("1.5.22");
    input(&mut t, prompt("p1", "hi"));
    let text = |s: &str| update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": s}}));
    let l = |s: &str| Some(s.to_owned());
    assert_eq!(labels(&t.on_line(&text("go"), 0)), [l("responding")]);
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "name": "run_command", "status": "in_progress", "rawInput": {}});
    assert_eq!(labels(&t.on_line(&update(call), 0)), [l("tool:run_command")]);
    let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed"});
    assert_eq!(labels(&t.on_line(&update(done), 0)), [l("requesting")], "no call runs: the row stops naming it");
    assert_eq!(labels(&t.on_line(&text("waiting"), 0)), [l("responding")]);
    let usage = update(json!({"sessionUpdate": "usage_update", "used": 1, "size": 2}));
    assert_eq!(labels(&t.on_line(&usage, 0)), [l("requesting")], "the text block stays open across the ended call");
    assert_eq!(labels(&t.on_line(&text(" still"), 0)), [l("responding")], "the next chunk names the stream again");
}

fn ended_call_with_open_tool() -> Translator {
    let mut t = opened("1.5.31");
    input(&mut t, prompt("p1", "go"));
    t.on_line(&tool("tool_call", "c1", "in_progress", Some(json!({}))), 0);
    t.on_line(&chunk("waiting"), 1);
    t.on_line(&update(json!({"sessionUpdate":"usage_update", "used":1, "size":2})), 2);
    t
}

#[test]
fn known_tool_progress_preserves_the_call_boundary_for_same_block_text() {
    let mut t = ended_call_with_open_tool();
    t.on_line(&tool("tool_call_update", "c1", "in_progress", None), 3);
    let resumed = t.on_line(&chunk(" again"), 4);
    assert_eq!(labels(&resumed), [Some("responding".into())], "only a new tool or chunk resumes the ended call");
    assert!(!resumed.events.iter().any(|e| matches!(e, ChatEvent::BlockStart { .. })));
}

#[test]
fn known_tool_completion_does_not_reopen_an_ended_text_call() {
    let mut t = ended_call_with_open_tool();
    let done = t.on_line(&tool("tool_call_update", "c1", "completed", None), 3);
    assert_eq!(labels(&done), [Some("requesting".into())], "a tool finishing after usage leaves the model between calls");
}

#[test]
fn session_info_update_emits_named_only_when_live_and_non_empty() {
    let title = |s: &str| update(json!({"sessionUpdate": "session_info_update", "title": s}));
    let mut pre = Translator::new(super::spec(std::path::Path::new("/work"), false));
    pre.start();
    assert!(pre.on_line(&title("Early"), 0).events.is_empty(), "pre-live updates wait until open");

    let mut t = opened("1.5.27");
    assert!(t.on_line(&title("   "), 0).events.is_empty(), "blank titles are ignored");
    assert_eq!(t.on_line(&title("  Fix spike naming  "), 0).events, [ChatEvent::Named { name: "Fix spike naming".into() }]);
}
