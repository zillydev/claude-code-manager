use proptest::prelude::*;

use super::*;
use crate::appearance::testkit::{assistant, call, text, turn, user};
use crate::session::Provider::{Agy, Claude, Codex};

fn slice(turns: &[Turn]) -> Option<String> {
    title_slice(Claude, turns, None)
}

#[test]
fn one_prompt_sends_its_opening_and_the_reply_alone() {
    let turns = [user("u1", "Fix the flaky open snapshot wait"), assistant(&["a1"], vec![text("The wait now polls the view.")])];
    assert_eq!(
        slice(&turns).as_deref(),
        Some("Opening request: Fix the flaky open snapshot wait\n\nLatest reply: The wait now polls the view.")
    );
}

#[test]
fn the_newest_requests_follow_the_opening_oldest_first() {
    let turns = [
        user("u1", "Migrate the billing tables to Postgres"),
        assistant(&["a1"], vec![text("Done.")]),
        user("u2", "now the invoices\n  table"),
        user("u3", "Draw a red fox logo"),
        assistant(&["a3"], vec![call("Bash", Some("ok")), text("Here is the fox."), text("In watercolor.")]),
    ];
    assert_eq!(
        slice(&turns).as_deref(),
        Some(
            "Opening request: Migrate the billing tables to Postgres\n\nLatest requests:\n- now the invoices table\n- Draw a red fox \
             logo\n\nLatest reply: Here is the fox. In watercolor."
        )
    );
}

#[test]
fn many_long_prompts_fit_within_what_claude_reads_newest_kept_and_the_reply_keeps_room() {
    let mut turns = vec![user("u0", &"o".repeat(400))];
    turns.extend((1..30).map(|i| user(&format!("u{i}"), &format!("{i:02} {}", "p".repeat(500)))));
    turns.push(assistant(&["a"], vec![text(&"r".repeat(5000))]));
    let got = slice(&turns).unwrap_or_default();
    assert!(got.chars().count() <= SLICE_MAX, "{} characters", got.chars().count());
    let opening = got.lines().next().unwrap_or_default();
    assert_eq!(opening.chars().count(), OPENING.len() + REQUEST_MAX, "the opening is cut to {REQUEST_MAX}");
    assert!(opening.ends_with('…'));
    let items: Vec<&str> = got.lines().filter(|l| l.starts_with("- ")).collect();
    assert!(!items.is_empty() && items.len() < 29, "as many as fit: {}", items.len());
    assert!(items.last().is_some_and(|l| l.starts_with("- 29 ")), "the newest is kept, last: {:?}", items.last());
    assert!(items.first().is_some_and(|l| l.starts_with(&format!("- {:02} ", 30 - items.len()))), "a run of the newest");
    let reply = got.split("Latest reply: ").nth(1).unwrap_or_default();
    assert!(reply.chars().count() >= REPLY_ROOM - 1 && reply.ends_with('…'), "the reply's head: {} chars", reply.chars().count());
}

#[test]
fn a_fork_sends_only_what_it_did_after_its_boundary() {
    let turns = [
        user("p1", "Parent's opening about Postgres"),
        assistant(&["pa1", "pa2"], vec![text("Parent reply")]),
        user("f1", "Now write the release notes"),
        assistant(&["fa1"], vec![text("Notes drafted.")]),
    ];
    let got = title_slice(Claude, &turns, Some("pa2"));
    assert_eq!(got.as_deref(), Some("Opening request: Now write the release notes\n\nLatest reply: Notes drafted."));
    assert_eq!(title_slice(Claude, &turns[..2], Some("pa2")), None, "a fork with no turn of its own has nothing to name");
    let unknown = title_slice(Claude, &turns, Some("not-here")).unwrap_or_default();
    assert!(unknown.starts_with("Opening request: Parent's opening"), "a boundary the turns lack keeps them all");
}

#[test]
fn commands_tool_results_meta_and_compactions_are_never_requests() {
    let turns = [
        turn(&["c1"], TurnKind::Command { command: "/model opus".into(), output: Some("Set model".into()) }),
        user("m1", "<local-command-stdout>Set model</local-command-stdout>"),
        user("m2", "<command-name>/clear</command-name>"),
        turn(&["k1"], TurnKind::Compaction { messages_before: 40, summary: Some("A long summary of everything".into()) }),
        user("u1", "Explain the queue machine"),
        turn(&["s1"], TurnKind::System { text: "Hook output".into() }),
        user("u2", "/compact"),
        assistant(&["a1"], vec![Block::Thinking { text: "hm".into(), summarized: true }, call("Read", Some("file text"))]),
    ];
    assert_eq!(slice(&turns).as_deref(), Some("Opening request: Explain the queue machine"));
}

#[test]
fn under_ten_characters_of_conversation_is_not_enough_to_name() {
    assert_eq!(slice(&[]), None);
    assert_eq!(slice(&[user("u1", "fix it")]), None, "6 characters");
    assert_eq!(slice(&[user("u1", "fix it"), assistant(&["a"], vec![text("ok")])]), None, "8 characters");
    assert_eq!(slice(&[user("u1", "/clear"), assistant(&["a"], vec![call("Bash", None)])]), None, "a command and a tool call");
    assert!(slice(&[user("u1", "fix the it")]).is_some(), "10 characters");
    assert_eq!(slice(&[assistant(&["a"], vec![text("A reply with no prompt")])]).as_deref(), Some("Latest reply: A reply with no prompt"));
}

#[test]
fn each_provider_classifies_its_own_user_lines() {
    let agy = [user("u1", "<USER_REQUEST>\nRename the sidebar tabs\n</USER_REQUEST>")];
    assert_eq!(title_slice(Agy, &agy, None).as_deref(), Some("Opening request: Rename the sidebar tabs"));
    let codex = [user("u1", "  Add a dark theme  ")];
    assert_eq!(title_slice(Codex, &codex, None).as_deref(), Some("Opening request: Add a dark theme"));
}

proptest! {
    #[test]
    fn any_conversation_fits_what_claude_reads(
        prompts in prop::collection::vec("[a-z ]{0,700}", 0..40),
        reply in "[a-z ]{0,3000}",
    ) {
        let mut turns: Vec<Turn> = prompts.iter().enumerate().map(|(i, p)| user(&format!("u{i}"), p)).collect();
        turns.push(assistant(&["a"], vec![text(&reply)]));
        if let Some(got) = slice(&turns) {
            prop_assert!(got.chars().count() <= SLICE_MAX);
        }
    }
}
