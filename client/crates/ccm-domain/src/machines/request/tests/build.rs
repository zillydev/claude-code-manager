use super::json::{J, from, obj};
use super::*;
use crate::backend::request::{PermissionKind, RequestAnswer, RequestBody, RequestSource};

fn questions_of(card: &RequestCard) -> &[crate::backend::request::Question] {
    match &card.body {
        RequestBody::Questions { questions } => questions,
        RequestBody::Permission(_) => panic!("expected questions, got {card:?}"),
    }
}

fn permission_of(card: &RequestCard) -> &crate::backend::request::Permission {
    match &card.body {
        RequestBody::Permission(p) => p,
        RequestBody::Questions { .. } => panic!("expected a permission, got {card:?}"),
    }
}

#[test]
fn ask_user_question_reads_both_multi_spellings_bare_options_and_previews() {
    let raw: Vec<RawQuestion> = from(J::A(vec![
        obj(&[
            ("question", J::S("Which?")),
            ("header", J::S("Pick")),
            ("multiSelect", J::B(true)),
            (
                "options",
                J::A(vec![obj(&[("label", J::S("A")), ("description", J::S("first")), ("preview", J::S("```\nx\n```"))]), J::S("B")]),
            ),
        ]),
        obj(&[("question", J::S("Agy?")), ("is_multi_select", J::B(true)), ("options", J::A(vec![J::S("x")]))]),
        obj(&[("question", J::S("Plain?")), ("header", J::Null), ("options", J::A(vec![]))]),
    ]))
    .unwrap_or_else(|e| panic!("{e}"));
    let card = claude_question("r1", raw, Some("agent-1".into())).unwrap_or_else(|| panic!("a card"));
    assert_eq!(card.source, RequestSource::ClaudeQuestion);
    assert_eq!(card.agent.as_deref(), Some("agent-1"));
    let qs = questions_of(&card);
    assert_eq!(qs.len(), 3);
    assert!(qs[0].multi_select && qs[1].multi_select && !qs[2].multi_select);
    assert_eq!((qs[0].key.as_str(), qs[0].header.as_deref(), qs[0].other.as_deref()), ("Which?", Some("Pick"), Some("Which?")));
    assert_eq!(qs[0].options[0].preview.as_deref(), Some("```\nx\n```"));
    assert_eq!(qs[0].options[0].description.as_deref(), Some("first"));
    assert_eq!((qs[0].options[1].label.as_str(), qs[0].options[1].value.as_str()), ("B", "B"));
    assert_eq!(qs[2].header, None);
    assert!(claude_question("r2", Vec::new(), None).is_none(), "no questions: the driver asks it as a permission");
}

#[test]
fn a_claude_permission_carries_its_reason_without_escapes_and_starts_on_deny_when_guarded() {
    let raw: RawClaudePermission = from(obj(&[
        ("subtype", J::S("can_use_tool")),
        ("tool_name", J::S("Bash")),
        ("decision_reason", J::S("\x1b[1mrm\x1b[22m of a \x1b]8;;https://x\x07mounted\x1b]8;;\x07 drive\r")),
        ("requires_user_interaction", J::B(true)),
        ("agent_id", J::S("sub")),
    ]))
    .unwrap_or_else(|e| panic!("{e}"));
    let card = claude_permission("p1", raw, RawToolInput::default(), "{\"command\":\"rm\"}".into());
    let p = permission_of(&card);
    assert_eq!(p.reason.as_deref(), Some("rm of a mounted drive"));
    assert!(p.default_deny);
    assert_eq!(p.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), [CLAUDE_ALLOW, CLAUDE_DENY]);
    assert_eq!(card.agent.as_deref(), Some("sub"));
    let described = RawClaudePermission { description: Some("List files\nmore".into()), ..RawClaudePermission::default() };
    assert_eq!(permission_of(&claude_permission("p2", described, RawToolInput::default(), String::new())).summary, "List files");
    assert!(!permission_of(&claude_perm("p3", false)).default_deny);
}

#[test]
fn agy_permission_options_keep_their_kinds_and_the_security_warning() {
    let options: Vec<RawAgyOption> = from(J::A(vec![
        obj(&[("optionId", J::S("a1")), ("name", J::S("Allow")), ("kind", J::S("allow_once"))]),
        obj(&[
            ("optionId", J::S("a2")),
            ("name", J::S("Always")),
            ("kind", J::S("allow_always")),
            ("_meta", obj(&[("agy.security.warning", obj(&[("title", J::S("Risky")), ("message", J::S("Any command"))]))])),
        ]),
        obj(&[("optionId", J::S("r1")), ("kind", J::S("reject_once"))]),
        obj(&[("optionId", J::S("w")), ("kind", J::S("weird"))]),
    ]))
    .unwrap_or_else(|e| panic!("{e}"));
    let call: RawAgyToolCall = from(obj(&[("toolCallId", J::S("call_9")), ("title", J::S("Run ls")), ("kind", J::S("execute"))]))
        .unwrap_or_else(|e| panic!("{e}"));
    let card = agy_request_permission("7", call, "{}".into(), options);
    assert_eq!(card.source, RequestSource::AgyPermission);
    let p = permission_of(&card);
    assert_eq!((p.tool.as_str(), p.summary.as_str()), ("execute", "Run ls"));
    let kinds: Vec<_> = p.options.iter().map(|o| o.kind).collect();
    assert_eq!(kinds, [PermissionKind::AllowOnce, PermissionKind::AllowAlways, PermissionKind::RejectOnce], "an unknown kind is left out");
    assert_eq!(p.options[1].warning.as_ref().and_then(|w| w.message.as_deref()), Some("Any command"));
    assert_eq!(p.options[2].label, "r1", "a nameless option shows its id");
}

#[test]
fn an_interaction_is_one_single_choice_question_answered_by_option_id() {
    let card = agy_interaction("8", &["yes", "no"]);
    assert_eq!(card.source, RequestSource::AgyInteraction);
    let qs = questions_of(&card);
    assert_eq!(qs.len(), 1);
    assert_eq!((qs[0].key.as_str(), qs[0].text.as_str(), qs[0].other.as_ref()), ("interaction_7", "Pick one", None));
    assert!(!qs[0].multi_select);
    assert_eq!(qs[0].options.iter().map(|o| o.value.as_str()).collect::<Vec<_>>(), ["yes", "no"]);
}

#[test]
fn a_form_orders_questions_by_number_and_folds_each_other_field_into_its_question() {
    let card = agy_form_card("9", 11);
    let qs = questions_of(&card);
    let keys: Vec<_> = qs.iter().map(|q| q.key.as_str()).collect();
    assert_eq!(keys, ["q1", "q2", "q3", "q4", "q5", "q6", "q7", "q8", "q9", "q10", "q11"]);
    assert!(qs.iter().all(|q| q.other.as_deref() == Some(&format!("{}_other", q.key)[..])));
    let fields = vec![
        field("title", &[], "string"),
        field("q2", &["x", "y"], "array"),
        field("q1", &[], "string"),
        field("q1_other", &[], "string"),
        field("q3_other", &[], "string"),
        field("q2", &["dup"], "string"),
    ];
    let card = agy_form("10", fields).unwrap_or_else(|| panic!("a card"));
    let qs = questions_of(&card);
    let shape: Vec<_> = qs.iter().map(|q| (q.key.as_str(), q.other.as_deref(), q.multi_select, q.options.len())).collect();
    // A text field keeps its own key for typed text; an orphan qN_other is a text question of its own.
    assert_eq!(shape, [("q1", Some("q1"), false, 0), ("q2", None, true, 2), ("q3_other", Some("q3_other"), false, 0)]);
    assert!(agy_form("11", vec![field("name", &[], "string")]).is_none());
}

#[test]
fn ansi_stripping_keeps_what_a_terminal_shows() {
    assert_eq!(strip_ansi("a\x1b[2Kb\x1b[1Ac\x1b(Bd\x1b7e"), "abcde");
    assert_eq!(strip_ansi("see \x1b]8;;https://x\x1b\\label\x1b]8;;\x1b\\ here"), "see label here");
    assert_eq!(strip_ansi("see \x1b]8;;https://x\x07label\x1b]8;;\x07 here"), "see label here");
    assert_eq!(strip_ansi("cut\x1b[3"), "cut");
    assert_eq!(strip_ansi("tail\x1b"), "tail");
    assert_eq!(strip_ansi("plain"), "plain");
    assert_eq!(strip_ansi("\x1b(é ok"), "é ok");
    // A `\r`-redrawn line keeps only its last redraw, as the transcript renders it.
    assert_eq!(strip_ansi("a\r\nb"), "a\nb");
    assert_eq!(strip_ansi("10%\r50%\r100%\ndone"), "100%\ndone");
    assert_eq!(strip_ansi("abc\r"), "abc");
    assert_eq!(strip_ansi("abc\r\r\ndef"), "abc\ndef");
    assert_eq!(strip_ansi("12345\rab"), "ab");
    assert_eq!(strip_ansi("x\n\x1b[32m10%\r\x1b[1m100%\x1b[0m"), "x\n100%");
}

#[test]
fn a_claude_permission_says_claudes_own_words_first_then_what_the_input_does() {
    let raw = |title: Option<&str>, description: Option<&str>| RawClaudePermission {
        tool_name: "Bash".into(),
        title: title.map(Into::into),
        description: description.map(Into::into),
        ..RawClaudePermission::default()
    };
    let input = RawToolInput {
        description: Some("Make the file".into()),
        command: Some("touch x\nmore".into()),
        file_path: Some("/x".into()),
        ..RawToolInput::default()
    };
    let summary =
        |raw: RawClaudePermission, input: RawToolInput| permission_of(&claude_permission("p", raw, input, String::new())).summary.clone();
    assert_eq!(summary(raw(Some("Claude's title"), Some("desc")), input.clone()), "Claude's title");
    assert_eq!(summary(raw(None, Some("\n desc\nmore")), input.clone()), "desc");
    assert_eq!(summary(raw(None, None), input.clone()), "Make the file");
    assert_eq!(summary(raw(None, None), RawToolInput { description: None, ..input }), "touch x");
    let path = RawToolInput { url: Some("https://x".into()), ..RawToolInput::default() };
    assert_eq!(summary(raw(None, None), path), "https://x");
    assert_eq!(summary(raw(None, None), RawToolInput::default()), "Bash", "with nothing said, the tool's name");
}

#[test]
fn a_question_without_its_text_is_asked_as_a_permission() {
    let blank = RawQuestion { question: String::new(), ..q("x", &["A"], false) };
    assert!(claude_question("r", vec![q("Fine?", &["A"], false), blank], None).is_none());
}

#[test]
fn an_agy_permission_names_its_tool_by_name_then_kind() {
    let call = |name: Option<&str>, kind: Option<&str>| RawAgyToolCall {
        tool_call_id: "call_1".into(),
        name: name.map(Into::into),
        title: Some("echo hi\nsecond".into()),
        kind: kind.map(Into::into),
    };
    let tool = |name, kind| permission_of(&agy_request_permission("1", call(name, kind), "{}".into(), Vec::new())).tool.clone();
    assert_eq!(tool(Some("run_command"), Some("execute")), "run_command");
    assert_eq!(tool(None, Some("execute")), "execute");
    assert_eq!(tool(Some(""), None), "tool");
    let card = agy_request_permission("1", call(None, None), "{}".into(), Vec::new());
    assert_eq!(permission_of(&card).summary, "echo hi");
}

proptest::proptest! {
    #[test]
    fn stripped_text_keeps_no_escape_or_carriage_return(text in "[ab1;\\[\\]\x1b\r\n\x07\\\\]{0,24}") {
        let plain = strip_ansi(&text);
        proptest::prop_assert!(!plain.contains(['\x1b', '\r']), "{:?} -> {:?}", text, plain);
        if !text.contains(['\x1b', '\r']) {
            proptest::prop_assert_eq!(plain, text);
        }
    }

    /// An option of a kind ACP does not define could mean anything, approval included: it is never shown, so neither a
    /// click nor a Dismiss (which picks the first `RejectOnce`) can send it.
    #[test]
    fn a_dismissed_agy_permission_only_ever_selects_a_reject_once(kinds in proptest::collection::vec(0usize..5, 0..6)) {
        const KINDS: [&str; 5] = ["allow_once", "allow_always", "reject_once", "reject_always", "allow_session"];
        let options: Vec<RawAgyOption> = kinds.iter().enumerate().map(|(i, k)| agy_opt(&format!("o{i}"), KINDS[*k])).collect();
        let call = RawAgyToolCall { tool_call_id: "call_1".into(), ..RawAgyToolCall::default() };
        let card = agy_request_permission("1", call, "{}".into(), options.clone());
        let raw_kind = |id: &str| options.iter().find(|o| o.option_id == id).map(|o| o.kind.clone()).unwrap_or_default();
        for shown in &permission_of(&card).options {
            proptest::prop_assert!(KINDS[..4].contains(&raw_kind(&shown.id).as_str()), "{:?} shown", shown);
        }
        match payload(&card, &RequestAnswer::Dismiss { reason: None, interrupt: false }) {
            Ok(AnswerPayload::AgySelected { option }) => proptest::prop_assert_eq!(raw_kind(&option), "reject_once"),
            Ok(AnswerPayload::AgyCancelled) => proptest::prop_assert!(!kinds.contains(&2), "{:?}", kinds),
            other => proptest::prop_assert!(false, "{:?}", other),
        }
    }

    /// Whatever fields a form carries, every question it asks can be answered: by an option, or by typing.
    #[test]
    fn every_form_question_takes_an_answer(spec in proptest::collection::vec((1u32..13, proptest::bool::ANY, 0usize..3), 0..6)) {
        let fields: Vec<RawFormField> = spec
            .iter()
            .map(|(n, other, options)| field(&format!("q{n}{}", if *other { "_other" } else { "" }), &["a", "b"][..*options], "string"))
            .collect();
        match agy_form("f", fields) {
            Some(card) => {
                for q in questions_of(&card) {
                    proptest::prop_assert!(!q.options.is_empty() || q.other.is_some(), "{:?}", q);
                }
            }
            // A lone `qN_other` is a question too: only a form with no numbered field asks nothing.
            None => proptest::prop_assert!(spec.is_empty(), "{:?}", spec),
        }
    }
}
