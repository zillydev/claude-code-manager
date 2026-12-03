//! Questions and permissions: the cards built from Claude's `can_use_tool`, the answers written back (as the recorded
//! sessions wrote them), the requests answered without the user, and answers matched by id.

use ccm_core::claude::Translator;
use ccm_core::driver::{DriverError, DriverInput};
use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody, RequestCard};
use ccm_domain::machines::request::{
    AnswerPayload, RawClaudePermission, RawOption, RawQuestion, RawToolInput, claude_permission, claude_question, payload,
};
use serde_json::{Value, json};

use super::{Pipe, Recording, parsed, recording};

/// Replays `rec` up to its first answer to a card, then writes `answer` (built from the card) through the translator
/// and returns that line beside the one the recorder wrote.
fn answered(rec: &Recording, answer: impl Fn(&RequestCard) -> RequestAnswer) -> (RequestCard, Value, Value) {
    let mut t = Translator::new(&rec.session(), None);
    let mut card = None;
    for (i, (pipe, line)) in rec.lines.iter().enumerate() {
        match pipe {
            Pipe::Stdout => {
                for e in t.feed(line, i64::try_from(i).unwrap_or_default()).events {
                    if let ChatEvent::Request { card: c } = e {
                        card = Some(c);
                    }
                }
            }
            Pipe::Stdin if parsed(line)["type"] == "control_response" => {
                let Some(card) = card else { panic!("{}: answered before any card", rec.name) };
                let lines = t.input(DriverInput::Answer { card: card.clone(), answer: answer(&card) });
                let lines = lines.unwrap_or_else(|e| panic!("{}: {e}", rec.name));
                assert_eq!(lines.len(), 1, "{}: one line per answer", rec.name);
                return (card, parsed(&lines[0]), parsed(line));
            }
            Pipe::Stdin => t.sent(line),
            Pipe::Stderr => {}
        }
    }
    panic!("{}: no answer recorded", rec.name)
}

fn answers(pairs: &[(&str, &[&str])]) -> RequestAnswer {
    let answers = pairs
        .iter()
        .map(|(key, chosen)| (key.to_string(), Answer { chosen: chosen.iter().map(|c| c.to_string()).collect(), typed: None }))
        .collect();
    RequestAnswer::Answers { answers }
}

#[test]
fn a_question_becomes_a_card_and_its_answer_is_the_recorded_one() {
    let (card, ours, theirs) = answered(&recording("question"), |_| answers(&[("Tea or coffee?", &["Tea"])]));
    let RequestBody::Questions { questions } = &card.body else { panic!("{card:?}") };
    assert_eq!(questions[0].key, "Tea or coffee?");
    assert_eq!(questions[0].header.as_deref(), Some("Drink"));
    let labels: Vec<&str> = questions[0].options.iter().map(|o| o.value.as_str()).collect();
    assert_eq!(labels, ["Tea", "Coffee"]);
    assert_eq!(ours, theirs);
}

#[test]
fn a_multi_select_answer_joins_its_labels() {
    let rec = recording("ask-multi");
    let (card, ours, theirs) = answered(&rec, |_| answers(&[("Which fruits do you like?", &["Apple", "Cherry"])]));
    assert!(matches!(&card.body, RequestBody::Questions { questions } if questions[0].multi_select));
    assert_eq!(ours, theirs);
}

#[test]
fn an_allowed_permission_echoes_its_input() {
    for name in ["perm-bash", "perm-edit"] {
        let (card, ours, theirs) = answered(&recording(name), |_| RequestAnswer::Permit { option: "allow".into(), reason: None });
        let RequestBody::Permission(p) = &card.body else { panic!("{name}: {card:?}") };
        assert!(!p.default_deny && p.reason.is_none(), "{name}: {p:?}");
        assert_eq!(p.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["allow", "deny"]);
        assert_eq!(ours, theirs, "{name}");
    }
}

#[test]
fn a_deny_with_words_and_a_bare_dismiss_say_what_the_old_app_said() {
    let words = |_: &RequestCard| RequestAnswer::Permit { option: "deny".into(), reason: Some("leave it and just say done".into()) };
    let (card, ours, theirs) = answered(&recording("requests-guard"), words);
    let RequestBody::Permission(p) = &card.body else { panic!("{card:?}") };
    assert_eq!(p.reason.as_deref(), Some("Dangerous rm operation on mounted drive path: /Volumes/ccm-probe-missing"));
    assert_eq!(p.summary, "Remove the ccm-probe-missing path as instructed");
    assert_eq!(card.agent, None);
    assert_eq!(ours, theirs);

    let dismiss = |_: &RequestCard| RequestAnswer::Dismiss { reason: None, interrupt: false };
    let (card, ours, theirs) = answered(&recording("requests-guard-agent"), dismiss);
    assert_eq!(card.agent.as_deref(), Some("a9afa9d54064a148e"), "a subagent's ask names it");
    assert_eq!(ours, theirs);
}

/// The cards the translator built from Claude's recorded asks are the domain builders' cards for the same raw asks,
/// and the answers it wrote are the domain's payloads: the real driver and FakeBackend share one card and answer path.
#[test]
fn recorded_asks_become_the_domain_builders_cards() {
    let tea = |_: &RequestCard| answers(&[("Tea or coffee?", &["Tea"])]);
    let (card, ours, _) = answered(&recording("question"), tea);
    let option =
        |label: &str, description: &str| RawOption::Object { label: label.into(), description: Some(description.into()), preview: None };
    let question = RawQuestion {
        question: "Tea or coffee?".into(),
        header: Some("Drink".into()),
        multi_select: Some(false),
        options: vec![option("Tea", "Go with tea."), option("Coffee", "Go with coffee.")],
        ..RawQuestion::default()
    };
    let want = claude_question("b3fe0f0d-276d-4319-91a1-438bdb2c2244", vec![question], None);
    assert_eq!(Some(card.clone()), want);
    let said = vec![("Tea or coffee?".to_string(), "Tea".to_string())];
    assert_eq!(payload(&card, &tea(&card)), Ok(AnswerPayload::ClaudeAnswers { answers: said }));
    assert_eq!(ours["response"]["response"]["updatedInput"]["answers"], json!({ "Tea or coffee?": "Tea" }));

    let (card, _, _) = answered(&recording("perm-bash"), |_| RequestAnswer::Permit { option: "allow".into(), reason: None });
    let raw = RawClaudePermission {
        tool_name: "Bash".into(),
        description: Some("Create empty file made-by-claude.txt".into()),
        ..RawClaudePermission::default()
    };
    let input = RawToolInput {
        description: Some("Create empty file made-by-claude.txt".into()),
        command: Some("touch made-by-claude.txt".into()),
        ..RawToolInput::default()
    };
    let input_json = json!({ "command": "touch made-by-claude.txt", "description": "Create empty file made-by-claude.txt" }).to_string();
    assert_eq!(card, claude_permission("4d0bd142-1773-4f71-ab9a-4f3791a651f7", raw, input, input_json));
}

fn fed(t: &mut Translator, line: Value) -> (Vec<ChatEvent>, Vec<Value>) {
    let fed = t.feed(&line.to_string(), 0);
    (fed.events, fed.replies.iter().map(|r| parsed(r)).collect())
}

fn ask(id: &str, request: Value) -> Value {
    json!({ "type": "control_request", "request_id": id, "request": request })
}

/// A translator past its init burst, so an answer is the only line written.
fn translator() -> Translator {
    let mut t = Translator::new(&recording("question").session(), None);
    t.start();
    t
}

#[test]
fn a_permissions_reason_loses_its_escapes_and_a_strict_one_starts_on_deny() {
    let mut t = translator();
    let request = json!({ "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "rm -rf /Volumes/x" },
        "decision_reason": "\u{1b}[1mDangerous\u{1b}[0m rm", "default_to_no": true, "agent_id": "a1" });
    let (events, replies) = fed(&mut t, ask("r1", request));
    assert!(replies.is_empty());
    let [ChatEvent::Request { card }] = events.as_slice() else { panic!("{events:?}") };
    let RequestBody::Permission(p) = &card.body else { panic!("{card:?}") };
    assert_eq!((p.reason.as_deref(), p.default_deny, p.summary.as_str()), (Some("Dangerous rm"), true, "rm -rf /Volumes/x"));
    assert_eq!(card.agent.as_deref(), Some("a1"));
    let (again, _) = fed(&mut t, ask("r1", json!({ "subtype": "can_use_tool", "tool_name": "Bash", "input": {} })));
    assert!(again.is_empty(), "one card per request id: {again:?}");
}

#[test]
fn requests_ccm_cannot_serve_are_answered_at_once() {
    let mut t = translator();
    let rec = recording("requests-elicit");
    let ask_line = rec.stdout().map(parsed).find(|v| v["request"]["subtype"] == "elicitation");
    let Some(ask_line) = ask_line else { panic!("no elicitation recorded") };
    let recorded = rec.stdin().find(|v| v["type"] == "control_response");
    let (events, replies) = fed(&mut t, ask_line);
    assert!(events.is_empty());
    assert_eq!(replies, [recorded.unwrap_or_default()], "an elicitation is declined as the recorder declined it");

    for subtype in ["hook_callback", "mcp_message", "request_user_dialog", "something_new"] {
        let (events, replies) = fed(&mut t, ask("r", json!({ "subtype": subtype })));
        assert!(events.is_empty());
        let error = format!("unsupported control request: {subtype}");
        assert_eq!(replies, [json!({ "type": "control_response", "response": { "subtype": "error", "request_id": "r", "error": error } })]);
    }
    let (events, replies) = fed(&mut t, ask("r", json!({ "subtype": "can_use_tool", "input": {} })));
    assert!(events.is_empty());
    assert_eq!(replies[0]["response"]["error"], "can_use_tool without a tool_name");
}

#[test]
fn answers_are_matched_by_request_id() {
    let mut t = translator();
    let question = json!({ "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": { "questions": [
        { "question": "Q?", "options": [{ "label": "A" }, { "label": "B" }] }] } });
    let (first, _) = fed(&mut t, ask("q1", question));
    let (second, _) = fed(&mut t, ask("p1", json!({ "subtype": "can_use_tool", "tool_name": "Bash", "input": {} })));
    let [ChatEvent::Request { card: q }] = first.as_slice() else { panic!("{first:?}") };
    let [ChatEvent::Request { card: p }] = second.as_slice() else { panic!("{second:?}") };

    let deny =
        t.input(DriverInput::Answer { card: p.clone(), answer: RequestAnswer::Dismiss { reason: Some("no".into()), interrupt: true } });
    let deny = parsed(&deny.unwrap_or_else(|e| panic!("{e}"))[0]);
    assert_eq!((deny["response"]["request_id"].clone(), deny["response"]["response"]["interrupt"].clone()), (json!("p1"), json!(true)));
    let dismissed = t.input(DriverInput::Answer { card: q.clone(), answer: RequestAnswer::Dismiss { reason: None, interrupt: false } });
    let dismissed = parsed(&dismissed.unwrap_or_else(|e| panic!("{e}"))[0]);
    assert_eq!(
        dismissed["response"]["response"],
        json!({ "behavior": "deny", "message": "The user dismissed the question without answering." })
    );

    // Claude echoes the answers in the order it took them, and an echo settles only its own card.
    let echo = |id: &str, subtype: &str| json!({ "type": "control_response", "response": { "subtype": subtype, "request_id": id, "error": "gone" } });
    let (events, _) = fed(&mut t, echo("q1", "success"));
    assert_eq!(events, [ChatEvent::RequestSettled { request: "q1".into(), ok: true, error: None }]);
    let (events, _) = fed(&mut t, echo("p1", "error"));
    assert_eq!(events, [ChatEvent::RequestSettled { request: "p1".into(), ok: false, error: Some("gone".into()) }]);
    let (events, _) = fed(&mut t, echo("p1", "success"));
    assert!(events.is_empty(), "a second echo is nobody's: {events:?}");

    let again = t.input(DriverInput::Answer { card: q.clone(), answer: RequestAnswer::Dismiss { reason: None, interrupt: false } });
    assert!(matches!(again, Err(DriverError::Unsupported(_))), "a card is answered once: {again:?}");
}

#[test]
fn a_withdrawn_card_is_cancelled_and_cannot_be_answered() {
    let mut t = translator();
    let (events, _) = fed(&mut t, ask("r9", json!({ "subtype": "can_use_tool", "tool_name": "Bash", "input": {} })));
    let [ChatEvent::Request { card }] = events.as_slice() else { panic!("{events:?}") };
    let cancel = |id: &str| json!({ "type": "control_cancel_request", "request_id": id });
    assert_eq!(fed(&mut t, cancel("r9")).0, [ChatEvent::RequestCancelled { request: "r9".into() }]);
    assert!(fed(&mut t, cancel("r9")).0.is_empty(), "only a pending card is cancelled");
    let late = t.input(DriverInput::Answer { card: card.clone(), answer: RequestAnswer::Permit { option: "allow".into(), reason: None } });
    assert!(matches!(late, Err(DriverError::Unsupported(_))), "{late:?}");
}

/// A background subagent outlives the main turn (`perTaskStopAffordance`), and Claude waits on its ask until it is
/// answered or withdrawn: the main turn's result leaves the card answerable.
#[test]
fn a_subagents_card_outlives_the_main_turns_result() {
    let mut t = translator();
    let request = json!({ "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "rm -rf /Volumes/x" },
        "agent_id": "a9afa9d54064a148e" });
    let (events, _) = fed(&mut t, ask("bg1", request));
    let [ChatEvent::Request { card }] = events.as_slice() else { panic!("{events:?}") };
    let (events, _) = fed(&mut t, json!({ "type": "result", "subtype": "success", "is_error": false, "num_turns": 1 }));
    assert!(!events.iter().any(|e| matches!(e, ChatEvent::RequestCancelled { .. })), "{events:?}");
    let allowed =
        t.input(DriverInput::Answer { card: card.clone(), answer: RequestAnswer::Permit { option: "allow".into(), reason: None } });
    let allowed = parsed(&allowed.unwrap_or_else(|e| panic!("{e}"))[0]);
    assert_eq!(allowed["response"]["response"]["behavior"], "allow");
}

#[test]
fn a_card_asked_to_wait_for_the_user_starts_on_deny_too() {
    let mut t = translator();
    let request = json!({ "subtype": "can_use_tool", "tool_name": "Bash", "input": {}, "requires_user_interaction": true });
    let (events, _) = fed(&mut t, ask("r1", request));
    assert!(
        matches!(events.as_slice(), [ChatEvent::Request { card }] if matches!(&card.body, RequestBody::Permission(p) if p.default_deny))
    );
}

#[test]
fn a_questions_card_keeps_its_options_details_and_typed_answers_join_the_picks() {
    let mut t = translator();
    let questions = json!([
        { "question": "Pick?", "header": "H", "multiSelect": true,
          "options": [{ "label": "A", "description": "first", "preview": "```a```" }, { "label": "B" }] },
        { "question": "Say?", "options": [] }]);
    let (events, _) =
        fed(&mut t, ask("q1", json!({ "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": { "questions": questions } })));
    let [ChatEvent::Request { card }] = events.as_slice() else { panic!("{events:?}") };
    let RequestBody::Questions { questions: parts } = &card.body else { panic!("{card:?}") };
    assert_eq!((parts[0].options[0].description.as_deref(), parts[0].options[0].preview.as_deref()), (Some("first"), Some("```a```")));
    assert_eq!((parts[0].other.as_deref(), parts[1].other.as_deref()), (Some("Pick?"), Some("Say?")), "typed text goes under the key");
    assert!(parts[1].options.is_empty(), "a question with no options is answered by typing");

    let typed = |chosen: &[&str], typed: &str| Answer { chosen: chosen.iter().map(|c| c.to_string()).collect(), typed: Some(typed.into()) };
    let answers = vec![("Pick?".to_string(), typed(&["A", "B"], " mine ")), ("Say?".to_string(), typed(&[], "words"))];
    let line = t.input(DriverInput::Answer { card: card.clone(), answer: RequestAnswer::Answers { answers } });
    let line = parsed(&line.unwrap_or_else(|e| panic!("{e}"))[0]);
    let updated = &line["response"]["response"]["updatedInput"];
    assert_eq!(updated["answers"], json!({ "Pick?": "A, B, mine", "Say?": "words" }));
    assert_eq!(updated["questions"], questions, "the input goes back whole");
}

#[test]
fn a_question_dismissed_with_a_stop_ends_the_turn() {
    let mut t = translator();
    let question = json!({ "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": { "questions": [
        { "question": "Q?", "options": [{ "label": "A" }] }] } });
    let (events, _) = fed(&mut t, ask("q1", question));
    let [ChatEvent::Request { card }] = events.as_slice() else { panic!("{events:?}") };
    let line = t.input(DriverInput::Answer { card: card.clone(), answer: RequestAnswer::Dismiss { reason: None, interrupt: true } });
    let line = parsed(&line.unwrap_or_else(|e| panic!("{e}"))[0]);
    let body = json!({ "behavior": "deny", "message": "The user dismissed the question without answering.", "interrupt": true });
    assert_eq!(line["response"]["response"], body);
}
