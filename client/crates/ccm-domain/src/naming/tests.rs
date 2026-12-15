use proptest::prelude::*;

use super::*;
use crate::session::Provider::{Agy, Claude};

fn claude(text: &str) -> NameLine<'_> {
    NameLine::User(Claude, text)
}

fn title(lines: &[NameLine<'_>]) -> String {
    Naming::of(lines.iter().copied()).heading().title
}

const FIRST: NameLine<'static> = NameLine::User(Claude, "first question");

#[test]
fn a_prompt_that_starts_with_a_tag_names_the_session() {
    for text in ["<div> why is this misaligned?", "<script>alert(1)</script> & more", "<pasted_content>a log</pasted_content> what broke?"]
    {
        assert_eq!(title(&[FIRST, claude(text)]), text);
        assert_eq!(title(&[claude(text)]), text, "the only prompt");
        assert_eq!(fork_label([claude(text)]).as_deref(), Some(text), "a fork's first typed prompt");
    }
}

#[test]
fn every_kind_of_prompt_counts() {
    let cases = [
        ("[Image #1] it shows like this", "[Image #1] it shows like this"),
        (
            "<command-message>deploy</command-message>\n<command-name>/deploy</command-name>\n<command-args>gateway</command-args>",
            "/deploy gateway",
        ),
        ("<command-name>/clear</command-name>\n<command-args></command-args>", "/clear"),
        ("<bash-input>git status &amp;&amp; ls</bash-input>", "! git status && ls"),
        ("/compact keep the plan", "/compact keep the plan"),
        ("! cargo test", "! cargo test"),
        ("  padded\n\nover lines  ", "padded over lines"),
    ];
    for (text, want) in cases {
        assert_eq!(title(&[FIRST, claude(text)]), want, "for {text:?}");
    }
    assert_eq!(UserLine::classify(Claude, "! cargo test"), UserLine::Shell("cargo test".into()));
    assert_eq!(UserLine::classify(Claude, "/compact keep"), UserLine::Command("/compact keep".into()));
}

#[test]
fn a_prompt_quoting_command_markup_keeps_its_own_words() {
    let text = "why does <command-name>/x</command-name> show?";
    assert_eq!(Naming::of([claude(text)]).heading(), Heading { title: text.into(), latest_prompt: Some(text.into()) });
}

#[test]
fn lines_that_are_not_prompts_do_not_replace_the_last_one() {
    let machinery = [
        ("<task-notification>\n<task-id>x</task-id>\n</task-notification>", Machinery::TaskNotification),
        ("[Request interrupted by user for tool use]", Machinery::Interrupted),
        ("<local-command-stdout>Set model to Opus</local-command-stdout>", Machinery::LocalCommand),
        ("<command-message>x</command-message>", Machinery::CommandEcho),
        ("<bash-stdout>ok</bash-stdout><bash-stderr></bash-stderr>", Machinery::ShellOutput),
        ("<system-reminder>\nThe date changed.\n</system-reminder>", Machinery::SystemReminder),
        (
            "Another Claude session sent a message:\n<teammate-message teammate_id=\"greeter\">\nhi\n</teammate-message>\n\nThis came from another session.",
            Machinery::PeerMessage,
        ),
        ("<cross-session-message from=\"uds:/tmp/s.sock\" from-name=\"e8\">\nhi\n</cross-session-message>", Machinery::PeerMessage),
        ("<agent-message from=\"a1\">\ndone\n</agent-message>", Machinery::PeerMessage),
        ("   ", Machinery::Empty),
    ];
    for (text, kind) in machinery {
        assert_eq!(UserLine::classify(Claude, text), UserLine::Machinery(kind), "for {text:?}");
        assert_eq!(title(&[FIRST, claude(text)]), "first question", "for {text:?}");
    }
}

#[test]
fn a_tag_quoted_later_in_a_prompt_stays_the_users() {
    for text in [
        "explain <bash-input>ls</bash-input>",
        "what does <task-notification> mean",
        "<agent-message without a close",
        "/Users/me/x is gone",
    ] {
        assert_eq!(UserLine::classify(Claude, text), UserLine::Prompt(text.to_owned()), "for {text:?}");
    }
}

#[test]
fn prose_after_a_leading_machinery_tag_keeps_the_line_a_prompt() {
    for text in [
        "<bash-stderr>err</bash-stderr> why did this happen?",
        "<bash-input>ls</bash-input> what does this do?",
        "<bash-stdout>ok</bash-stdout><bash-stderr></bash-stderr>\nwhy is stderr empty?",
        "<command-name>/clear</command-name> explain this",
        "<command-message>x</command-message> what is this echo?",
        "<command-name>/x</command-name> explain <command-args>y</command-args>",
        "<task-notification><status>failed</status></task-notification> why did this fail?",
        "<local-command-stdout>Set model</local-command-stdout> which model is that?",
        "<local-command-caveat>Caveat</local-command-caveat>\n\nwhat is this caveat?",
        "<bash-stdout>ok</bash-stdout><command-name>/x</command-name>",
        "<command-name>/clear</command-name> versus <command-name>/compact</command-name>",
        "<bash-stdout>a</bash-stdout> differs from <bash-stdout>b</bash-stdout>",
        "<task-notification><status>failed</status></task-notification> vs <task-notification><status>killed</status></task-notification>",
    ] {
        assert_eq!(UserLine::classify(Claude, text), UserLine::Prompt(text.to_owned()), "for {text:?}");
    }
}

#[test]
fn claude_codes_own_multi_tag_lines_stay_machinery() {
    let cases = [
        ("<bash-stdout>a</bash-stdout>\n<bash-stderr>b</bash-stderr>\n", UserLine::Machinery(Machinery::ShellOutput)),
        ("<bash-stderr>b</bash-stderr><bash-stdout>a</bash-stdout>", UserLine::Machinery(Machinery::ShellOutput)),
        ("<bash-input>git log &amp;&amp; ls</bash-input>", UserLine::Shell("git log && ls".into())),
        (
            "<command-message>review</command-message>\n<command-name>/review</command-name>\n<skill-format>true</skill-format>",
            UserLine::Command("/review".into()),
        ),
        (
            "<command-message>m</command-message>\n<command-name>/model</command-name>\n<command-args>sonnet</command-args>",
            UserLine::Command("/model sonnet".into()),
        ),
        ("<command-message>x</command-message>\n<command-args></command-args>", UserLine::Machinery(Machinery::CommandEcho)),
        (
            "<local-command-stdout>Running as @review</local-command-stdout>\n<forked-skill-launch>{}</forked-skill-launch>",
            UserLine::Machinery(Machinery::LocalCommand),
        ),
        (
            "<local-command-stdout>a review quoting </local-command-stdout> mid-output</local-command-stdout>",
            UserLine::Machinery(Machinery::LocalCommand),
        ),
        ("<task-notification>\n<status>completed</status>\n</task-notification>\n", UserLine::Machinery(Machinery::TaskNotification)),
    ];
    for (text, want) in cases {
        assert_eq!(UserLine::classify(Claude, text), want, "for {text:?}");
    }
}

#[test]
fn the_title_prefers_rename_then_ai_title_then_prompt_then_the_record() {
    let rename = NameLine::Rename("renamed");
    let ai = NameLine::AiTitle("Generated name");
    let record = NameLine::LastPromptRecord("recorded only here");
    assert_eq!(title(&[]), UNTITLED);
    assert_eq!(title(&[record]), "recorded only here");
    assert_eq!(title(&[claude("<local-command-stdout>noise</local-command-stdout>"), record]), "recorded only here");
    assert_eq!(title(&[FIRST, record]), "first question", "the record only fills in for a missing prompt");
    let noise = NameLine::LastPromptRecord("<local-command-stdout>x</local-command-stdout>");
    assert_eq!(title(&[record, noise]), "recorded only here", "a record is sorted like a prompt");
    assert_eq!(title(&[noise]), UNTITLED);
    assert_eq!(title(&[ai, FIRST]), "Generated name");
    assert_eq!(title(&[FIRST, rename, ai, claude("newer")]), "renamed");
    assert_eq!(title(&[FIRST, NameLine::AiTitle("  "), NameLine::Rename("")]), "first question", "blank names never count");
    let naming = Naming::of([FIRST, ai, claude("a newer prompt")]);
    assert_eq!(naming.heading(), Heading { title: "Generated name".into(), latest_prompt: Some("a newer prompt".into()) });
    let marked = Naming::of([NameLine::Rename("<command-name>/x</command-name><command-args>y</command-args>")]);
    assert_eq!(marked.heading().title, "/x y");
    let long = format!("a\n{}", "b".repeat(80));
    let renamed = Naming::of([NameLine::Rename(&long)]).heading().title;
    assert_eq!((renamed.chars().count(), renamed.starts_with("a b"), renamed.ends_with('…')), (TITLE_MAX_CHARS, true, true));
}

#[test]
fn pushing_lines_matches_reading_them_all_at_once() {
    let all = [FIRST, NameLine::AiTitle("t"), claude("p2"), NameLine::Rename("r"), claude("p3")];
    let mut naming = Naming::default();
    all.iter().for_each(|l| naming.push(*l));
    assert_eq!(naming, Naming::of(all));
}

#[test]
fn agy_prompts_come_out_of_their_envelope() {
    let wrapped = "<USER_REQUEST>\nfix the test\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: 2026-11-24T15:56:17+05:30.\n</ADDITIONAL_METADATA>\n<USER_SETTINGS_CHANGE>\nThe user changed setting `Model Selection`.\n</USER_SETTINGS_CHANGE>";
    assert_eq!(agy_user_text(wrapped), "fix the test");
    assert_eq!(agy_user_text("plain prompt"), "plain prompt");
    assert_eq!(agy_user_text("<ADDITIONAL_METADATA>\nx\n</ADDITIONAL_METADATA>\n<USER_REQUEST>\nfirst\n</USER_REQUEST>"), "first");
    let settings = "<USER_SETTINGS_CHANGE>\nchanged\n</USER_SETTINGS_CHANGE>\n<ADDITIONAL_METADATA>\nt\n</ADDITIONAL_METADATA>";
    assert_eq!(UserLine::classify(Agy, settings), UserLine::Machinery(Machinery::AgyEnvelope));
    let quoting = "<USER_REQUEST>\nwhat is <ADDITIONAL_METADATA>x</ADDITIONAL_METADATA> for?\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nt\n</ADDITIONAL_METADATA>";
    assert_eq!(agy_user_text(quoting), "what is <ADDITIONAL_METADATA>x</ADDITIONAL_METADATA> for?");
    assert_eq!(UserLine::classify(Agy, "<USER_REQUEST>\n/rename new name\n</USER_REQUEST>").typed(), None);
    assert!(UserLine::classify(Agy, "<USER_REQUEST>\n<task-notification> is my literal question\n</USER_REQUEST>").typed().is_some());
    assert_eq!(title(&[NameLine::User(Agy, wrapped), NameLine::User(Agy, settings)]), "fix the test");
}

#[test]
fn a_forks_label_is_its_rename_else_its_first_typed_prompt() {
    assert_eq!(fork_label([]), None);
    assert_eq!(
        fork_label([claude("/compact"), claude("<bash-input>ls</bash-input>"), claude("! ls"), claude("first typed"), claude("second")])
            .as_deref(),
        Some("first typed")
    );
    assert_eq!(fork_label([claude("typed"), NameLine::Rename("r1"), NameLine::Rename("r2"), NameLine::Rename(" ")]).as_deref(), Some("r2"));
}

#[test]
fn titles_are_one_line_and_cut_to_the_limit() {
    let out = truncate_title(&"x".repeat(100));
    assert!(out.ends_with('…'));
    assert_eq!(out.chars().count(), TITLE_MAX_CHARS);
    assert_eq!(truncate_title(&"é".repeat(TITLE_MAX_CHARS)), "é".repeat(TITLE_MAX_CHARS));
    assert_eq!(one_line(" a \n\t b "), "a b");
}

/// Text no machinery rule claims: it starts with neither `<`, `/`, `!` nor `[`.
fn plain_prompt() -> impl Strategy<Value = String> {
    "[a-zA-Z0-9(\"'#*][a-zA-Z0-9 <>/!.,?\n]{0,80}"
}

/// A prompt that starts with a tag no CLI writes, including near misses of the machinery tags (`<commander>`, `<bash-x>`).
fn tag_prompt() -> impl Strategy<Value = String> {
    let near = prop::sample::select(vec!["", "command", "bash-", "task-", "system-", "local-", "agent-message"]);
    (near, "[a-z_][a-z_-]{0,11}", "[a-zA-Z0-9 <>/.?]{0,40}").prop_map(|(near, tag, rest)| format!("<{near}{tag}>{rest}")).prop_filter(
        "a machinery tag",
        |t| {
            let machinery = ["<command-", "<local-command-", "<task-notification>", "<system-reminder>", "<agent-message>"];
            !machinery.iter().any(|m| t.starts_with(m))
        },
    )
}

const EARLIER: [&str; 3] = ["first question", "<command-name>/x</command-name>", "<local-command-stdout>o</local-command-stdout>"];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn any_prompt_not_starting_with_machinery_names_the_session(
        text in prop_oneof![plain_prompt(), tag_prompt()],
        earlier in prop::sample::select(EARLIER.to_vec()),
        provider in prop::sample::select(vec![Claude, Agy]),
    ) {
        let lines = [NameLine::User(Claude, earlier), NameLine::LastPromptRecord("older"), NameLine::User(provider, &text)];
        let heading = Naming::of(lines).heading();
        prop_assert_eq!(&heading.title, &truncate_title(&text));
        prop_assert_eq!(heading.latest_prompt, Some(truncate_title(&text)));
        let line = UserLine::classify(provider, &text);
        prop_assert_eq!(line.typed(), Some(text.trim()));
        prop_assert!(heading.title.chars().count() <= TITLE_MAX_CHARS && !heading.title.contains('\n'));
    }
}
