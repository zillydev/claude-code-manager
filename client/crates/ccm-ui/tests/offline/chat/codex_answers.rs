//! A question Codex waited on (`codex-wire/ask-question-0.175.0`, a real turn), once answered: the user's answer bubble,
//! as Claude's questions get, whether the turn ran in this window or the session is opened later.

use ccm_domain::SessionId;

use super::codex::{QUESTION_PROMPT, first_send, seed};
use super::past_dwell;
use crate::support::{Elements, Replay, Seed, TestApp, click, elements, reveal, settle};
use crate::test_app::fixtures::FIXTURES;

const TRACE: &str = "codex-wire/ask-question-0.175.0";
const ROLLOUT: &str = "codex-wire/ask-question-0.175.0.rollout.jsonl";
/// The rollout's lines through the question, and all of them.
const ASKED: usize = 6;
const WHOLE: usize = 10;
const THREAD: &str = "01a25f72-5376-7562-b17f-584aebacf73f";
const QUESTION: &str = "Which language should I use for the hello-world CLI?";
/// The answer map as the recorded output holds it.
const RECORDED: &str = r#"{\"answers\":{\"language\":{\"answers\":[\"Rust\"]}}}"#;

/// The recorded session, its question answered with `entries`, on disk for a window to open.
pub(crate) fn answered(entries: &'static [&'static str]) -> Seed {
    seed(Replay::new("codex-wire/model-list-0.175.0")).copy(move |root, _| {
        let (work, day) = (root.join("codex-work"), root.join("codex/sessions/2026/12/10"));
        std::fs::create_dir_all(&work).and_then(|()| std::fs::create_dir_all(&day)).unwrap_or_else(|e| panic!("{e}"));
        let whole = std::fs::read_to_string(format!("{FIXTURES}/{ROLLOUT}")).unwrap_or_else(|e| panic!("{e}"));
        assert!(whole.contains(RECORDED), "the recorded answer");
        let output = serde_json::json!({ "answers": { "language": { "answers": entries } } }).to_string();
        let said = whole.replace(RECORDED, &output.replace('"', "\\\"")).replace("/sandbox/workspace", &work.display().to_string());
        std::fs::write(day.join(format!("rollout-2026-12-10T10-14-17-{THREAD}.jsonl")), said).unwrap_or_else(|e| panic!("{e}"));
    })
}

pub(crate) fn open(app: &mut TestApp) {
    let session = SessionId::new(THREAD).unwrap_or_else(|e| panic!("{e}"));
    let key = format!("session:{THREAD}");
    reveal(&mut app.rt, &key);
    click(&mut app.rt, &key);
    app.until_shown(&session);
    settle(&mut app.rt);
}

/// Nothing in the transcript reads as the call's JSON or its row.
fn no_raw_call(tree: &Elements) {
    let raw = |t: &&&str| t.contains("\"answers\"") || t.contains("\"questions\"") || t.contains("request_user_input");
    assert_eq!(tree.texts_under("main").iter().filter(raw).count(), 0, "{:?}", tree.texts_under("main"));
}

#[test]
fn an_answered_question_opens_as_the_users_answer_bubble() {
    let mut app = answered(&["Rust (Recommended)", "user_note: 2024 edition"]).start();
    open(&mut app);
    let tree = elements(&app.rt);
    let options = ["Rust (Recommended) — Use Cargo to build and run the CLI.", "Go — Use the Go toolchain to build and run the CLI."];
    assert_eq!(tree.texts_under("ask-answer"), ["LANGUAGE", QUESTION, options[0], options[1], "2024 edition"]);
    no_raw_call(&tree);
}

#[test]
fn a_question_closed_without_an_answer_says_so() {
    let mut app = answered(&[]).start();
    open(&mut app);
    let tree = elements(&app.rt);
    assert_eq!(tree.texts_under("ask-answer").last(), Some(&"Dismissed without an answer"));
    no_raw_call(&tree);
}

#[test]
fn answering_the_card_leaves_the_bubble_in_the_transcript() {
    let play = Replay::new(TRACE).part(ROLLOUT, 0..ASKED, "item/tool/requestUserInput").part(ROLLOUT, ASKED..WHOLE, "turn/completed");
    let mut app = seed(play).start();
    first_send(&mut app, QUESTION_PROMPT);
    app.pump_until("Codex's card", |rt| rt.find("card-option-0").is_some());
    past_dwell(&mut app);
    click(&mut app.rt, "card-option-0");
    app.pump_until("the answer in the transcript", |rt| rt.find("chat-card").is_none() && elements(rt).has("ask-answer"));
    settle(&mut app.rt);
    let tree = elements(&app.rt);
    assert_eq!(tree.texts_under("ask-answer").last(), Some(&"Rust"), "what the rollout records, no option's whole label");
    no_raw_call(&tree);
}
