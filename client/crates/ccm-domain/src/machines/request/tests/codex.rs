use super::*;
use crate::backend::request::{Answer, PermissionKind, RequestAnswer, RequestBody, RequestSource};

fn approval(decisions: &[&str]) -> RequestCard {
    let raw = RawCodexApproval {
        tool: "exec_command".into(),
        summary: "touch made.txt".into(),
        input_json: r#"{"cmd":"touch made.txt"}"#.into(),
        reason: Some("Allow `touch made.txt`?".into()),
        decisions: decisions.iter().map(|d| (*d).to_owned()).collect(),
    };
    codex_permission("0", raw, None)
}

fn options(card: &RequestCard) -> Vec<(&str, &str, PermissionKind)> {
    let RequestBody::Permission(p) = &card.body else { panic!("a permission") };
    p.options.iter().map(|o| (o.id.as_str(), o.label.as_str(), o.kind)).collect()
}

fn decision(card: &RequestCard, answer: RequestAnswer) -> String {
    match payload(card, &answer) {
        Ok(AnswerPayload::CodexDecision { decision }) => decision,
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_approval_without_decisions_offers_allow_allow_for_the_session_and_deny() {
    let card = approval(&[]);
    assert_eq!(card.source, RequestSource::CodexApproval);
    assert_eq!(
        options(&card),
        [
            ("accept", "Allow", PermissionKind::AllowOnce),
            ("acceptForSession", "Allow for this session", PermissionKind::AllowAlways),
            ("decline", "Deny", PermissionKind::RejectOnce),
        ]
    );
    let permit = |option: &str| RequestAnswer::Permit { option: option.into(), reason: None };
    assert_eq!(decision(&card, permit("acceptForSession")), "acceptForSession");
    assert_eq!(decision(&card, RequestAnswer::Dismiss { reason: None, interrupt: false }), "decline");
}

#[test]
fn an_approval_offers_only_what_codex_lists_and_always_a_deny() {
    // What codex 0.175.0 lists for a shell command under on-request: no decline, no session allow.
    let card = approval(&["accept", "acceptWithExecpolicyAmendment", "cancel"]);
    assert_eq!(options(&card), [("accept", "Allow", PermissionKind::AllowOnce), ("cancel", "Deny and stop", PermissionKind::RejectOnce)]);
    assert_eq!(decision(&card, RequestAnswer::Dismiss { reason: None, interrupt: true }), "cancel");
    let only_unknown = approval(&["acceptWithExecpolicyAmendment"]);
    assert_eq!(options(&only_unknown), [("cancel", "Deny and stop", PermissionKind::RejectOnce)]);
    let both = approval(&["decline", "cancel", "accept"]);
    assert_eq!(options(&both).iter().map(|o| o.0).collect::<Vec<_>>(), ["decline", "accept"]);
    let unlisted = payload(&card, &RequestAnswer::Permit { option: "decline".into(), reason: None });
    assert!(unlisted.is_err(), "a decision the card does not offer is refused: {unlisted:?}");
    let worded = payload(&card, &RequestAnswer::Permit { option: "cancel".into(), reason: Some("use a temp dir".into()) });
    assert!(worded.is_err(), "a decision carries no words, so words are refused rather than dropped: {worded:?}");
}

#[test]
fn a_question_answers_by_its_id_with_labels_then_typed_text_and_a_dismiss_answers_nothing() {
    let raw = vec![
        RawCodexQuestion {
            id: "language".into(),
            header: Some("Language".into()),
            question: "Which language?".into(),
            is_other: true,
            is_secret: false,
            options: Some(vec![
                RawCodexOption { label: "Rust (Recommended)".into(), description: Some("Cargo".into()) },
                RawCodexOption { label: "Go".into(), description: None },
            ]),
        },
        RawCodexQuestion {
            id: "name".into(),
            header: None,
            question: "Its name?".into(),
            is_other: false,
            is_secret: false,
            options: None,
        },
        RawCodexQuestion { id: String::new(), header: None, question: "no id".into(), is_other: false, is_secret: false, options: None },
    ];
    let card = codex_questions("0", raw, None).unwrap_or_else(|| panic!("a card"));
    let RequestBody::Questions { questions } = &card.body else { panic!("questions") };
    assert_eq!(questions.len(), 2, "a question with no id cannot be answered");
    assert_eq!((questions[0].other.as_deref(), questions[1].other.as_deref()), (Some("language"), Some("name")));
    let answer = |key: &str, chosen: &[&str], typed: Option<&str>| {
        (key.to_owned(), Answer { chosen: chosen.iter().map(|c| (*c).to_owned()).collect(), typed: typed.map(str::to_owned) })
    };
    let got =
        payload(&card, &RequestAnswer::Answers { answers: vec![answer("name", &[], Some(" hi ")), answer("language", &["Go"], None)] });
    let want = vec![("language".to_owned(), vec!["Go".to_owned()]), ("name".to_owned(), vec!["hi".to_owned()])];
    assert_eq!(got, Ok(AnswerPayload::CodexAnswers { answers: want }));
    let dismissed = payload(&card, &RequestAnswer::Dismiss { reason: None, interrupt: false });
    assert_eq!(dismissed, Ok(AnswerPayload::CodexAnswers { answers: Vec::new() }));
    assert_eq!(asker(&card), "Codex");
    assert_eq!(codex_questions("1", Vec::new(), None), None);
}

#[test]
fn an_is_secret_question_is_a_secret_part_whose_kept_text_never_goes_back_to_the_box() {
    let wire = serde_json::json!([
        {"id": "token", "header": "Token", "question": "Paste your API token", "isOther": false, "isSecret": true, "options": null},
        {"id": "where", "header": "Where", "question": "Which host?", "isOther": true, "options": [{"label": "prod"}]},
    ]);
    let raw: Vec<RawCodexQuestion> = serde_json::from_value(wire).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((raw[0].is_secret, raw[1].is_secret), (true, false), "`isSecret` is read, and false when absent");
    let card = codex_questions("0", raw, None).unwrap_or_else(|| panic!("a card"));
    let RequestBody::Questions { questions } = &card.body else { panic!("questions") };
    assert_eq!((questions[0].secret, questions[1].secret), (true, false));
    let mut s = CardState::new(&card);
    assert!(takes_secret(&card, &s), "the first part's box text is a secret");
    s.shown_at = Some(0);
    let step = step_card(&card, &mut s, &CardInput::Box { text: "hunter2".into() }, ARRIVAL_DWELL_MS);
    assert!(step.clear_box && step.answer.is_none(), "the secret leaves the box for the card");
    assert!(!takes_secret(&card, &s), "the second part takes plain text");
    assert_eq!(s.typed[0].as_deref(), Some("hunter2"), "the card keeps it to send");
    assert!(s.kept_typed(&card).is_empty(), "a withdrawn card never hands the secret back to the box");
    let sent = step_card(&card, &mut s, &CardInput::Box { text: "staging".into() }, ARRIVAL_DWELL_MS);
    let answer = sent.answer.unwrap_or_else(|| panic!("both parts answered"));
    let want = vec![("token".to_owned(), vec!["hunter2".to_owned()]), ("where".to_owned(), vec!["staging".to_owned()])];
    assert_eq!(payload(&card, &answer), Ok(AnswerPayload::CodexAnswers { answers: want }));
}
