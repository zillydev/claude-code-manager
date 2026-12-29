use super::*;
use crate::backend::request::{Answer, Permission, PermissionKind, PermissionOption, RequestAnswer, RequestBody, RequestSource};

fn ans(key: &str, chosen: &[&str], typed: Option<&str>) -> (String, Answer) {
    (key.into(), Answer { chosen: chosen.iter().map(|c| (*c).into()).collect(), typed: typed.map(Into::into) })
}

fn answers(list: Vec<(String, Answer)>) -> RequestAnswer {
    RequestAnswer::Answers { answers: list }
}

fn permit(option: &str, reason: Option<&str>) -> RequestAnswer {
    RequestAnswer::Permit { option: option.into(), reason: reason.map(Into::into) }
}

#[test]
fn claude_answers_join_labels_in_option_order_then_the_typed_text() {
    let card = claude_q("r", &[("Pick", &["A", "B", "C"], true), ("Why", &["x"], false)]);
    let got = payload(&card, &answers(vec![ans("Why", &[], Some(" mine ")), ans("Pick", &["C", "A"], Some("also"))]));
    let want = vec![("Pick".to_string(), "A, C, also".to_string()), ("Why".to_string(), "mine".to_string())];
    assert_eq!(got, Ok(AnswerPayload::ClaudeAnswers { answers: want }));
    assert_eq!(
        payload(&card, &RequestAnswer::Dismiss { reason: None, interrupt: false }),
        Ok(AnswerPayload::ClaudeDeny { message: QUESTION_DISMISSED.into() })
    );
}

#[test]
fn an_answer_that_does_not_fit_its_card_is_an_error() {
    let card = claude_q("r", &[("Pick", &["A", "B"], false)]);
    for bad in [
        answers(vec![ans("Nope", &["A"], None)]),
        answers(vec![ans("Pick", &["Z"], None)]),
        answers(vec![ans("Pick", &["A", "B"], None)]),
        answers(vec![ans("Pick", &[], Some("  "))]),
        answers(vec![ans("Pick", &["A"], None), ans("Pick", &["B"], None)]),
        answers(Vec::new()),
        permit("allow", None),
    ] {
        assert!(payload(&card, &bad).is_err(), "{bad:?}");
    }
    let interaction = agy_interaction("i", &["yes", "no"]);
    assert!(payload(&interaction, &answers(vec![ans("interaction_7", &[], Some("typed"))])).is_err(), "an interaction takes no text");
    assert!(payload(&claude_perm("p", false), &answers(vec![ans("x", &["y"], None)])).is_err());
    assert!(payload(&claude_perm("p", false), &permit("maybe", None)).is_err());
}

#[test]
fn a_claude_permission_allows_or_denies_in_the_tuis_words() {
    let card = claude_perm("p", true);
    assert_eq!(payload(&card, &permit(CLAUDE_ALLOW, None)), Ok(AnswerPayload::ClaudeAllow));
    assert_eq!(payload(&card, &permit(CLAUDE_DENY, None)), Ok(AnswerPayload::ClaudeDeny { message: PERMISSION_DENIED.into() }));
    let worded = payload(&card, &permit(CLAUDE_DENY, Some("use a temp dir")));
    let message = "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT \
                   written to the file). To tell you how to proceed, the user said:\nuse a temp dir";
    assert_eq!(worded, Ok(AnswerPayload::ClaudeDeny { message: message.into() }));
    let dismissed = payload(&card, &RequestAnswer::Dismiss { reason: Some("no".into()), interrupt: true });
    assert_eq!(dismissed, Ok(AnswerPayload::ClaudeDeny { message: deny_message("no") }));
}

#[test]
fn agy_permissions_and_interactions_select_an_option_id() {
    let card = agy_perm("7");
    assert_eq!(payload(&card, &permit("allow_always", None)), Ok(AnswerPayload::AgySelected { option: "allow_always".into() }));
    assert_eq!(payload(&card, &permit("reject_once", None)), Ok(AnswerPayload::AgySelected { option: "reject_once".into() }));
    assert!(payload(&card, &permit("reject_once", Some("words"))).is_err(), "words ACP cannot carry are refused, never dropped");
    let dismissed = payload(&card, &RequestAnswer::Dismiss { reason: None, interrupt: false });
    assert_eq!(dismissed, Ok(AnswerPayload::AgySelected { option: "reject_once".into() }), "a dismiss rejects once");
    let interaction = agy_interaction("8", &["yes", "no"]);
    assert_eq!(
        payload(&interaction, &answers(vec![ans("interaction_7", &["no"], None)])),
        Ok(AnswerPayload::AgySelected { option: "no".into() })
    );
    assert_eq!(payload(&interaction, &RequestAnswer::Dismiss { reason: None, interrupt: false }), Ok(AnswerPayload::AgyCancelled));
}

#[test]
fn a_form_writes_choices_to_qn_and_typed_text_to_qn_other_in_question_order() {
    let card = agy_form_card("f", 10);
    let got = payload(&card, &answers(vec![ans("q10", &["b"], Some("why")), ans("q2", &[], Some("own")), ans("q1", &["a"], None)]));
    let text = |s: &str| FormValue::Text(s.into());
    let want =
        vec![("q1".into(), text("a")), ("q2_other".into(), text("own")), ("q10".into(), text("b")), ("q10_other".into(), text("why"))];
    assert_eq!(got, Ok(AnswerPayload::AgyFormAccept { content: want }));
    assert_eq!(payload(&card, &RequestAnswer::Dismiss { reason: None, interrupt: false }), Ok(AnswerPayload::AgyFormDecline));
    let multi = agy_form("m", vec![field("q1", &["x", "y", "z"], "array"), field("q2", &[], "string")]).unwrap_or_else(|| panic!("a card"));
    let got = payload(&multi, &answers(vec![ans("q1", &["z", "x"], None), ans("q2", &[], Some("free"))]));
    let want = vec![("q1".into(), FormValue::List(vec!["x".into(), "z".into()])), ("q2".into(), text("free"))];
    assert_eq!(got, Ok(AnswerPayload::AgyFormAccept { content: want }));
}

/// OpenCode ends the whole turn on a refusal that says nothing, so only an answer meant to stop it says nothing.
#[test]
fn an_opencode_refusal_carries_words_unless_it_is_to_end_the_turn() {
    let options = [("once", PermissionKind::AllowOnce), ("always", PermissionKind::AllowAlways), ("reject", PermissionKind::RejectOnce)];
    let options = options.map(|(id, kind)| PermissionOption { id: id.into(), label: id.into(), kind, warning: None }).to_vec();
    let RequestBody::Permission(asked) = claude_perm("per_1", false).body else { panic!("a permission") };
    let body = RequestBody::Permission(Permission { options, ..asked });
    let card = RequestCard::new("per_1", RequestSource::OpenCodePermission, body, None);
    let reply = |decision: &str, message: Option<&str>| {
        Ok(AnswerPayload::OpenCodeReply { decision: decision.into(), message: message.map(Into::into) })
    };
    let dismiss = |interrupt, reason: Option<&str>| RequestAnswer::Dismiss { reason: reason.map(Into::into), interrupt };
    for (answer, want) in [
        (permit("once", None), reply("once", None)),
        (permit("always", None), reply("always", None)),
        (permit("reject", Some(" use rg ")), reply("reject", Some("use rg"))),
        (permit("reject", Some(" ")), reply("reject", Some(PERMISSION_DENIED))),
        (permit("reject", None), reply("reject", Some(PERMISSION_DENIED))),
        (dismiss(false, None), reply("reject", Some(PERMISSION_DENIED))),
        (dismiss(false, Some("not now")), reply("reject", Some("not now"))),
        (dismiss(true, Some("not now")), reply("reject", None)),
    ] {
        assert_eq!(payload(&card, &answer), want, "{answer:?}");
    }
}

/// `questions.jsonl`: `{"q0": "Green, my own", "q1": ["S", "XL"], "q2": "Bob"}`.
#[test]
fn an_opencode_form_writes_typed_text_under_the_fields_own_key() {
    let form = claude_q("frm_1", &[("q0", &["Red", "Blue"], false), ("q1", &["S", "M"], true), ("q2", &[], false)]);
    let card = RequestCard { source: RequestSource::OpenCodeForm, ..form };
    let said = answers(vec![ans("q2", &[], Some("Bob")), ans("q0", &[], Some("Green, my own")), ans("q1", &["S"], Some("XL"))]);
    let answer = vec![
        ("q0".to_owned(), FormValue::Text("Green, my own".into())),
        ("q1".to_owned(), FormValue::List(vec!["S".into(), "XL".into()])),
        ("q2".to_owned(), FormValue::Text("Bob".into())),
    ];
    assert_eq!(payload(&card, &said), Ok(AnswerPayload::OpenCodeForm { answer }));
    let one = |chosen: &[&str], typed| payload(&card, &answers(vec![ans("q0", chosen, typed)]));
    let text = |text: &str| Ok(AnswerPayload::OpenCodeForm { answer: vec![("q0".to_owned(), FormValue::Text(text.into()))] });
    assert_eq!(one(&["Red"], None), text("Red"));
    assert_eq!(one(&["Red"], Some("dark")), text("Red, dark"), "a field takes one text");
    let dismissed = |interrupt| payload(&card, &RequestAnswer::Dismiss { reason: None, interrupt });
    assert_eq!(dismissed(false), Ok(AnswerPayload::OpenCodeFormCancel { message: Some(QUESTION_DISMISSED.into()) }));
    assert_eq!(dismissed(true), Ok(AnswerPayload::OpenCodeFormCancel { message: None }), "without words the turn ends");
}

#[test]
fn a_source_that_never_asks_its_card_is_refused_not_answered_as_another_cli() {
    let dismiss = RequestAnswer::Dismiss { reason: None, interrupt: false };
    let permissions =
        [RequestSource::ClaudePermission, RequestSource::AgyPermission, RequestSource::CodexApproval, RequestSource::OpenCodePermission];
    for source in permissions {
        let card = RequestCard { source, ..claude_q("r", &[("Pick", &["A"], false)]) };
        assert!(payload(&card, &answers(vec![ans("Pick", &["A"], None)])).is_err(), "{source:?}");
        assert!(payload(&card, &dismiss).is_err(), "{source:?}");
    }
    let questions = [
        RequestSource::ClaudeQuestion,
        RequestSource::AgyInteraction,
        RequestSource::AgyForm,
        RequestSource::CodexQuestion,
        RequestSource::OpenCodeForm,
    ];
    for source in questions {
        let card = RequestCard { source, ..claude_perm("p", false) };
        assert!(payload(&card, &permit(CLAUDE_ALLOW, None)).is_err(), "{source:?}");
        assert!(payload(&card, &dismiss).is_err(), "{source:?}");
    }
}
