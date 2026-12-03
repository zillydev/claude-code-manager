//! Questions, permissions and forms over the stand-in: the card each becomes and the reply each answer writes.

use ccm_core::driver::DriverInput;
use ccm_domain::backend::chat::{ChatEvent, RunState};
use ccm_domain::backend::request::{Answer, PermissionKind, RequestAnswer, RequestBody, RequestCard, RequestSource};

use super::Run;

fn card(run: &mut Run) -> RequestCard {
    let ChatEvent::Request { card } = run.until("a card", |e| matches!(e, ChatEvent::Request { .. })) else { panic!() };
    run.until("RequiresAction", |e| matches!(e, ChatEvent::Run { run: RunState::RequiresAction }));
    card
}

fn answer(run: &mut Run, card: RequestCard, answer: RequestAnswer) {
    let id = card.id.clone();
    run.input(DriverInput::Answer { card, answer });
    run.until("settled", |e| matches!(e, ChatEvent::RequestSettled { request, ok: true, .. } if *request == id));
    run.turn_ended();
}

fn answers(list: &[(&str, &[&str], Option<&str>)]) -> RequestAnswer {
    let answers = list
        .iter()
        .map(|(key, chosen, typed)| {
            (key.to_string(), Answer { chosen: chosen.iter().map(|c| c.to_string()).collect(), typed: typed.map(str::to_string) })
        })
        .collect();
    RequestAnswer::Answers { answers }
}

#[test]
fn an_interaction_permission_is_a_single_choice_question() {
    let mut run = Run::start();
    run.prompt("p1", "ask", false);
    let card = card(&mut run);
    assert_eq!(card.source, RequestSource::AgyInteraction);
    let RequestBody::Questions { questions } = &card.body else { panic!("{card:?}") };
    let q = &questions[0];
    assert_eq!((q.key.as_str(), q.text.as_str(), q.multi_select), ("interaction_1", "Which color do you prefer?", false));
    assert_eq!(
        q.options.iter().map(|o| (o.value.as_str(), o.label.as_str())).collect::<Vec<_>>(),
        [("opt_red", "Red"), ("opt_blue", "Blue")]
    );
    answer(&mut run, card, answers(&[("interaction_1", &["opt_blue"], None)]));
    assert_eq!(run.text(), "answered opt_blue");
    run.close();
}

#[test]
fn a_permission_carries_its_option_kinds_and_the_security_warning() {
    let mut run = Run::start();
    run.prompt("p1", "perm", false);
    let card = card(&mut run);
    assert_eq!((card.source, card.id.as_str()), (RequestSource::AgyPermission, "1"));
    let RequestBody::Permission(permission) = &card.body else { panic!("{card:?}") };
    assert_eq!((permission.tool.as_str(), permission.summary.as_str()), ("run_command", "echo hi"));
    assert!(permission.input_json.contains("CommandLine"));
    let kinds: Vec<_> = permission.options.iter().map(|o| (o.id.as_str(), o.kind, o.warning.is_some())).collect();
    assert_eq!(
        kinds,
        [
            ("allow", PermissionKind::AllowOnce, false),
            ("always", PermissionKind::AllowAlways, true),
            ("deny", PermissionKind::RejectOnce, false)
        ]
    );
    let warning = permission.options[1].warning.clone().unwrap_or_else(|| panic!("no warning"));
    assert_eq!(warning.title.as_deref(), Some("Always allow echo?"));
    assert_eq!(warning.message.as_deref(), Some("Every later echo runs unasked."));
    answer(&mut run, card, RequestAnswer::Permit { option: "allow".into(), reason: None });
    assert!(run.seen.iter().any(|e| matches!(e, ChatEvent::ToolDone { tool_id, is_error: false } if tool_id == "call_1")));
    assert_eq!(run.text(), "permitted allow");
    let reply = run.written().into_iter().find(|l| l["id"] == "1" && l.get("result").is_some());
    assert_eq!(reply.map(|r| r["result"].clone()), Some(serde_json::json!({"outcome": {"outcome": "selected", "optionId": "allow"}})));
    run.close();
}

#[test]
fn a_dismissed_permission_selects_reject_once() {
    let mut run = Run::start();
    run.prompt("p1", "perm", false);
    let card = card(&mut run);
    answer(&mut run, card, RequestAnswer::Dismiss { reason: None, interrupt: false });
    assert!(run.seen.iter().any(|e| matches!(e, ChatEvent::ToolDone { is_error: true, .. })));
    assert_eq!(run.text(), "permitted deny");
    run.close();
}

#[test]
fn a_form_orders_its_questions_by_number_and_answers_reach_their_keys() {
    let mut run = Run::start();
    run.prompt("p1", "form", false);
    let card = card(&mut run);
    assert_eq!(card.source, RequestSource::AgyForm);
    let RequestBody::Questions { questions } = &card.body else { panic!("{card:?}") };
    let keys: Vec<_> = questions.iter().map(|q| q.key.as_str()).collect();
    assert_eq!(keys, ["q1", "q2", "q3", "q4", "q5", "q6", "q7", "q8", "q9", "q10"]);
    assert_eq!(questions[9].other.as_deref(), Some("q10_other"));
    assert_eq!(questions[9].text, "Question 10?");
    assert!(questions[1].multi_select && !questions[0].multi_select);
    assert_eq!(questions[1].options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Apple", "Pear"]);
    answer(&mut run, card, answers(&[("q10", &["2"], None), ("q2", &["1", "2"], None), ("q1", &[], Some("mango"))]));
    let sent: serde_json::Value =
        serde_json::from_str(run.text().trim_start_matches("form ")).unwrap_or_else(|e| panic!("{e}: {}", run.text()));
    assert_eq!(sent, serde_json::json!({"action": "accept", "content": {"q1_other": "mango", "q10": "2", "q2": ["1", "2"]}}));
    run.close();
}

#[test]
fn stop_over_an_open_card_cancels_it_before_the_turn_ends() {
    let mut run = Run::start();
    run.prompt("p1", "ask", false);
    let card = card(&mut run);
    run.input(DriverInput::Interrupt { for_prompts: Vec::new() });
    run.until("RequestCancelled", |e| matches!(e, ChatEvent::RequestCancelled { request } if *request == card.id));
    let ended = run.turn_ended();
    assert!(matches!(ended, ChatEvent::TurnEnded { interrupted: true, .. }), "{ended:?}");
    assert_eq!(run.text(), "answered cancelled");
    run.close();
}
