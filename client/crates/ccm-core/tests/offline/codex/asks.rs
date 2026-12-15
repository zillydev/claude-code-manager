//! What Codex asks, against scripted `codex app-server` lines shaped as 0.175.0 sent them: approvals and questions as
//! cards answered on the request's own id (`0` included), a Stop refusing every open ask before it interrupts, a card
//! Codex resolved elsewhere leaving, and a subagent's thread asking while its turns stay its own.

use ccm_core::driver::DriverInput;
use ccm_domain::backend::chat::{ChatEvent, RunState};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody, RequestCard, RequestSource};
use serde_json::{Value, json};

use super::replay::spec;
use super::translate::{Open, THREAD, TURN, lines};

const ITEM: &str = "exec-c24e87ec";

fn command_approval(id: Value, decisions: Value) -> Value {
    json!({"id": id, "method": "item/commandExecution/requestApproval", "params": {
        "kind": "command", "threadId": THREAD, "turnId": TURN, "itemId": ITEM, "startedAtMs": 1,
        "reason": "Allow `touch made.txt` to write in the current folder?", "command": "/bin/zsh -lc 'touch made.txt'",
        "cwd": "/sandbox/workspace", "commandActions": [{"type": "unknown", "command": "touch made.txt"}],
        "availableDecisions": decisions}})
}

impl Open {
    /// Codex sends server request `line`; the card it made, if any.
    fn asked(&mut self, line: Value) -> Option<RequestCard> {
        let out = self.t.on_line(&line.to_string(), 0);
        self.keep(out);
        self.events.iter().rev().find_map(|e| if let ChatEvent::Request { card } = e { Some(card.clone()) } else { None })
    }

    fn answer(&mut self, card: &RequestCard, answer: RequestAnswer) -> Vec<Value> {
        let out = self.t.input(DriverInput::Answer { card: card.clone(), answer }, 0).unwrap_or_else(|e| panic!("{e}"));
        let written = lines(&out);
        self.keep(out);
        written
    }

    fn runs(&self) -> Vec<RunState> {
        self.events.iter().filter_map(|e| if let ChatEvent::Run { run } = e { Some(*run) } else { None }).collect()
    }
}

fn permit(option: &str) -> RequestAnswer {
    RequestAnswer::Permit { option: option.into(), reason: None }
}

#[test]
fn a_command_approval_is_a_card_offering_what_codex_lists_answered_on_request_id_zero() {
    let mut open = Open::new(spec());
    open.running();
    open.take();
    let decisions = json!(["accept", {"acceptWithExecpolicyAmendment": {"execpolicy_amendment": ["touch", "made.txt"]}}, "cancel"]);
    let card = open.asked(command_approval(json!(0), decisions)).unwrap_or_else(|| panic!("a card"));
    assert_eq!((card.id.as_str(), card.source, card.agent.as_deref()), ("0", RequestSource::CodexApproval, None));
    let RequestBody::Permission(p) = &card.body else { panic!("a permission") };
    assert_eq!((p.tool.as_str(), p.summary.as_str()), ("exec_command", "touch made.txt"));
    assert_eq!(serde_json::from_str::<Value>(&p.input_json).ok(), Some(json!({"cmd": "touch made.txt", "cwd": "/sandbox/workspace"})));
    assert_eq!(p.reason.as_deref(), Some("Allow `touch made.txt` to write in the current folder?"));
    assert_eq!(p.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["accept", "cancel"]);
    assert_eq!(open.runs(), [RunState::RequiresAction]);
    let written = open.answer(&card, permit("accept"));
    assert_eq!(written, [json!({"id": 0, "result": {"decision": "accept"}})]);
    let settled = open.events.iter().any(|e| matches!(e, ChatEvent::RequestSettled { request, ok: true, .. } if request == "0"));
    assert!(settled);
    assert_eq!(open.runs(), [RunState::RequiresAction, RunState::Running]);
    // Codex says it heard the answer: the card is already gone, so nothing more is said of it.
    open.take();
    open.hear("serverRequest/resolved", json!({"threadId": THREAD, "requestId": 0}));
    assert!(open.events.is_empty(), "{:?}", open.events);
}

#[test]
fn a_file_change_approval_draws_the_change_it_names_and_a_deny_declines() {
    let mut open = Open::new(spec());
    open.running();
    let change = json!({"type": "fileChange", "id": "exec-4e3f", "status": "inProgress", "changes": [
        {"path": "/sandbox/workspace/notes.txt", "kind": {"type": "update", "move_path": null}, "diff": "@@ -2 +2,2 @@\n beta\n+gamma\n"}]});
    open.hear("item/started", json!({"threadId": THREAD, "turnId": TURN, "item": change}));
    let line = json!({"id": 7, "method": "item/fileChange/requestApproval", "params": {
        "threadId": THREAD, "turnId": TURN, "itemId": "exec-4e3f", "startedAtMs": 1, "reason": null, "grantRoot": null}});
    let card = open.asked(line).unwrap_or_else(|| panic!("a card"));
    let RequestBody::Permission(p) = &card.body else { panic!("a permission") };
    assert_eq!((p.tool.as_str(), p.summary.as_str()), ("apply_patch", "/sandbox/workspace/notes.txt"));
    let input: Value = serde_json::from_str(&p.input_json).unwrap_or_default();
    assert_eq!(input["unified_diff"], json!("@@ -2 +2,2 @@\n beta\n+gamma\n"));
    assert_eq!(p.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["accept", "acceptForSession", "decline"]);
    assert_eq!(open.answer(&card, permit("acceptForSession")), [json!({"id": 7, "result": {"decision": "acceptForSession"}})]);
    let again = open.asked(line_with_id(8)).unwrap_or_else(|| panic!("a second card"));
    let dismissed = open.answer(&again, RequestAnswer::Dismiss { reason: None, interrupt: false });
    assert_eq!(dismissed, [json!({"id": 8, "result": {"decision": "decline"}})], "a dismissed card denies, and the turn goes on");
}

fn line_with_id(id: u64) -> Value {
    json!({"id": id, "method": "item/fileChange/requestApproval", "params": {
        "threadId": THREAD, "turnId": TURN, "itemId": "exec-4e3f", "startedAtMs": 1}})
}

#[test]
fn a_stop_refuses_every_open_ask_before_it_interrupts_and_settles_on_the_interrupted_turn() {
    let mut open = Open::new(spec());
    open.running();
    open.asked(command_approval(json!(0), json!(["accept", "cancel"])));
    let question = json!({"id": 1, "method": "item/tool/requestUserInput", "params": {"threadId": THREAD, "turnId": TURN,
        "itemId": "call_q", "isBlocking": true, "questions": [{"id": "language", "header": "Language", "question": "Which?",
        "isOther": true, "isSecret": false, "options": [{"label": "Rust", "description": "r"}]}]}});
    open.asked(question);
    open.take();
    let out = open
        .t
        .input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false }, 0)
        .unwrap_or_else(|e| panic!("{e}"));
    let written = lines(&out);
    open.keep(out);
    assert_eq!(written[0], json!({"id": 0, "result": {"decision": "cancel"}}));
    assert_eq!(written[1], json!({"id": 1, "result": {"answers": {}}}));
    assert_eq!(written[2]["method"], json!("turn/interrupt"));
    assert_eq!(written[2]["params"], json!({"threadId": THREAD, "turnId": TURN}));
    let cancelled: Vec<&str> = open
        .events
        .iter()
        .filter_map(|e| if let ChatEvent::RequestCancelled { request } = e { Some(request.as_str()) } else { None })
        .collect();
    assert_eq!(cancelled, ["0", "1"]);
    open.hear("serverRequest/resolved", json!({"threadId": THREAD, "requestId": 0}));
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "interrupted", "items": []}}));
    let ended = open.events.iter().find_map(|e| if let ChatEvent::TurnEnded { interrupted, .. } = e { Some(*interrupted) } else { None });
    assert_eq!(ended, Some(true));
    assert_eq!(open.runs().last(), Some(&RunState::Idle));
}

#[test]
fn a_card_codex_resolved_elsewhere_leaves_and_the_turn_runs_on() {
    let mut open = Open::new(spec());
    open.running();
    open.asked(command_approval(json!(3), json!(null)));
    open.take();
    open.hear("serverRequest/resolved", json!({"threadId": THREAD, "requestId": 3}));
    assert_eq!(open.events, [ChatEvent::RequestCancelled { request: "3".into() }, ChatEvent::Run { run: RunState::Running }]);
    let late = open.t.input(DriverInput::Answer { card: card_named("3"), answer: permit("accept") }, 0);
    assert!(late.is_err(), "an answer to a card Codex no longer holds is refused");
}

fn card_named(id: &str) -> RequestCard {
    let raw = ccm_domain::machines::request::RawCodexApproval::default();
    ccm_domain::machines::request::codex_permission(id, raw, None)
}

#[test]
fn a_question_answers_each_question_by_its_id_with_labels_and_typed_text() {
    let mut open = Open::new(spec());
    open.running();
    let line = json!({"id": 0, "method": "item/tool/requestUserInput", "params": {"threadId": THREAD, "turnId": TURN,
        "itemId": "call_q", "isBlocking": true, "questions": [
            {"id": "language", "header": "Language", "question": "Which language?", "isOther": true, "isSecret": false,
             "options": [{"label": "Rust (Recommended)", "description": "Cargo"}, {"label": "Go", "description": "go run"}]},
            {"id": "name", "header": "Name", "question": "Its name?", "isOther": false, "isSecret": false, "options": null}]}});
    let card = open.asked(line).unwrap_or_else(|| panic!("a card"));
    assert_eq!(card.source, RequestSource::CodexQuestion);
    let answers = vec![
        ("language".to_owned(), Answer { chosen: vec!["Rust (Recommended)".into()], typed: Some("2024 edition".into()) }),
        ("name".to_owned(), Answer { chosen: Vec::new(), typed: Some("hello".into()) }),
    ];
    let written = open.answer(&card, RequestAnswer::Answers { answers });
    let want = json!({"id": 0, "result": {"answers": {
        "language": {"answers": ["Rust (Recommended)", "2024 edition"]}, "name": {"answers": ["hello"]}}}});
    assert_eq!(written, [want]);
}

#[test]
fn an_mcp_tool_s_approval_is_a_card_answered_as_an_elicitation_and_any_other_elicitation_is_declined() {
    let mut open = Open::new(spec());
    open.running();
    let line = json!({"id": 0, "method": "mcpServer/elicitation/request", "params": {"threadId": THREAD, "turnId": TURN,
        "serverName": "echo", "mode": "form", "message": "Allow the echo MCP server to run tool \"shout\"?",
        "_meta": {"codex_approval_kind": "mcp_tool_call", "persist": ["session", "always"], "tool_name": "shout",
            "tool_description": "Returns the given text in upper case.", "tool_params": {"text": "hello"}},
        "requestedSchema": {"type": "object", "properties": {}}}});
    let card = open.asked(line).unwrap_or_else(|| panic!("a card"));
    let RequestBody::Permission(p) = &card.body else { panic!("a permission") };
    assert_eq!((p.tool.as_str(), p.input_json.as_str()), ("mcp__echo__shout", r#"{"text":"hello"}"#));
    assert_eq!(p.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["accept", "decline"]);
    assert_eq!(open.answer(&card, permit("accept")), [json!({"id": 0, "result": {"action": "accept", "content": null}})]);
    open.take();
    let form = json!({"id": 1, "method": "mcpServer/elicitation/request", "params": {"threadId": THREAD, "serverName": "echo",
        "mode": "form", "message": "Your name?", "requestedSchema": {"type": "object", "properties": {"name": {"type": "string"}}}}});
    let out = open.t.on_line(&form.to_string(), 0);
    assert_eq!(lines(&out), [json!({"id": 1, "result": {"action": "decline"}})]);
    assert!(out.events.is_empty(), "no card for a form: {:?}", out.events);
}

#[test]
fn a_subagent_s_turn_stays_its_own_while_what_it_asks_is_shown_as_a_subagent_s() {
    let mut open = Open::new(spec());
    open.running();
    open.take();
    let child = "019-child";
    open.hear("turn/started", json!({"threadId": child, "turn": {"id": "019-child-turn"}}));
    open.hear(
        "item/started",
        json!({"threadId": child, "turnId": "019-child-turn",
        "item": {"type": "agentMessage", "id": "msg_child", "text": ""}}),
    );
    open.hear("turn/completed", json!({"threadId": child, "turn": {"id": "019-child-turn", "status": "completed", "items": []}}));
    assert!(open.events.is_empty(), "the child's turn is not the session's: {:?}", open.events);
    let mut line = command_approval(json!(4), json!(null));
    line["params"]["threadId"] = json!(child);
    let card = open.asked(line).unwrap_or_else(|| panic!("a card"));
    assert_eq!(card.agent.as_deref(), Some(child));
    // The session's own turn ends; what the subagent asks stays until Codex resolves it.
    open.take();
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "completed", "items": []}}));
    assert!(!open.events.iter().any(|e| matches!(e, ChatEvent::RequestCancelled { .. })), "{:?}", open.events);
    open.hear("serverRequest/resolved", json!({"threadId": child, "requestId": 4}));
    assert!(open.events.iter().any(|e| matches!(e, ChatEvent::RequestCancelled { request } if request == "4")));
}

#[test]
fn a_subagent_s_file_change_approval_draws_the_change_its_thread_started() {
    let mut open = Open::new(spec());
    open.running();
    let child = "019-child";
    let change = json!({"type": "fileChange", "id": "exec-child", "status": "inProgress", "changes": [
        {"path": "/sandbox/workspace/child.txt", "kind": {"type": "add"}, "diff": "+hello\n"}]});
    open.hear("item/started", json!({"threadId": child, "turnId": "019-child-turn", "item": change}));
    open.take();
    let line = json!({"id": 9, "method": "item/fileChange/requestApproval", "params": {
        "threadId": child, "turnId": "019-child-turn", "itemId": "exec-child", "startedAtMs": 1}});
    let card = open.asked(line).unwrap_or_else(|| panic!("a card"));
    let RequestBody::Permission(p) = &card.body else { panic!("a permission") };
    assert_eq!((p.summary.as_str(), card.agent.as_deref()), ("/sandbox/workspace/child.txt", Some(child)));
    let input: Value = serde_json::from_str(&p.input_json).unwrap_or_default();
    assert_eq!(input["unified_diff"], json!("+hello\n"));
    assert!(
        !open.events.iter().any(|e| matches!(e, ChatEvent::BlockStart { .. })),
        "the child's item is not the session's: {:?}",
        open.events
    );
}
