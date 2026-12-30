//! A Codex question whose answer `isSecret`: the recorded `ask-question` trace with the flag set and its options gone, as
//! no prompt makes Codex set it. The box goes secure for it (its bullets are the picture's), stores no draft of it and gives back the
//! draft it held once the answer reaches Codex.

use ccm_domain::backend::composer::session_key;
use ccm_ui::WindowShell;
use rune::{Key, Runtime};

use super::codex::{QUESTION_PROMPT, first_send, seed};
use super::{box_text, enter, past_dwell};

use crate::support::{Replay, SHIFT, TestApp, click, elements, press, type_text};

pub(crate) const SECRET: &str = "hunter2-s3cr3t";
const OPTIONS: &str = r#"[{"label": "Rust (Recommended)", "description": "Use Cargo to build and run the CLI."}, {"label": "Go", "description": "Use the Go toolchain to build and run the CLI."}]"#;

/// The recorded question trace asking for a token, `isSecret`, with no options.
pub(crate) fn secret_question() -> Replay {
    Replay::new("codex-wire/ask-question-0.175.0")
        .edit(r#""isSecret": false"#, r#""isSecret": true"#)
        .edit(OPTIONS, "null")
        .edit(r#""header": "Language""#, r#""header": "Token""#)
        .edit("Which language should I use for the hello-world CLI?", "Paste the deploy token the hello-world CLI should use.")
}

/// Every element's text in the window.
fn drawn(rt: &Runtime<WindowShell>) -> String {
    elements(rt).0.iter().filter_map(|e| e.text.clone()).collect::<Vec<_>>().join("\n")
}

/// Every file the Manager wrote under its folder but the CLIs' stdin logs, which hold the answer Codex was sent.
fn stored(app: &TestApp) -> String {
    fn walk(dir: &std::path::Path, out: &mut String) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            if path.is_dir() && path.file_name().is_some_and(|n| n != "cli") {
                walk(&path, out);
            } else if path.is_file() {
                out.push_str(&String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default()));
            }
        }
    }
    let mut out = String::new();
    walk(app.config.path(), &mut out);
    out
}

#[test]
fn a_secret_answer_is_masked_in_the_box_never_stored_and_reaches_codex_by_its_question_id() {
    let mut app = seed(secret_question().hold("asked", "item/tool/requestUserInput")).start();
    first_send(&mut app, QUESTION_PROMPT);
    app.hold("asked");
    type_text(&mut app.rt, "draft kept");
    app.release("asked");
    app.pump_until("Codex's secret card", |rt| rt.find("card-own").is_some());
    assert!(app.rt.state.session().chat.draft.is_secure(), "the box is secure for the secret part");
    assert_eq!(box_text(&app.rt), "", "the plain draft is parked, not masked into the answer");
    let id = app.rt.state.session().active_id().cloned().unwrap_or_else(|| panic!("no session"));
    let key = session_key(&id);
    app.pump_until("the parked draft stored", |rt| rt.state.shared().composer_doc().draft(&key) == "draft kept");
    assert!(app.rt.state.session().has_draft(&id), "a parked draft still counts as an unsent draft");

    past_dwell(&mut app);
    type_text(&mut app.rt, SECRET);
    app.rt.frame(0.0);
    app.rt.frame(ccm_ui::tokens::chat::DRAFT_SAVE.as_secs_f64());
    let tree = elements(&app.rt);
    assert_eq!(tree.text("composer"), None, "a secure field reports no text to the tree or assistive tools");
    assert_eq!(tree.label("composer"), Some("Secret answer"));
    assert!(!drawn(&app.rt).contains(SECRET), "no element draws the secret");

    enter(&mut app.rt);
    let want = format!(r#"{{"id":0,"result":{{"answers":{{"language":{{"answers":["{SECRET}"]}}}}}}}}"#);
    let wire = || std::fs::read_to_string(app.config.path().join("cli/stdin-codex.log")).unwrap_or_default();
    assert!(
        ccm_core::timing::poll_until(crate::test_app::NEVER, || wire().contains(&want)),
        "the secret under the question's id: {}",
        wire()
    );
    app.pump_until("the card gone and the draft back", |rt| rt.find("chat-card").is_none() && box_text(rt) == "draft kept");
    assert!(!app.rt.state.session().chat.draft.is_secure(), "the box is plain again");
    app.pump_until("the turn over", |rt| rt.state.session().chat().is_some_and(|c| c.run == ccm_domain::backend::chat::RunState::Idle));
    super::quit(&mut app.rt);
    assert!(!stored(&app).contains(SECRET), "the secret is in no file the Manager wrote");
    assert!(!drawn(&app.rt).contains(SECRET));
}

#[test]
fn shift_enter_on_the_secret_box_sends_no_prompt_and_keeps_the_secret_off_the_wire() {
    let mut app = seed(secret_question()).start();
    first_send(&mut app, QUESTION_PROMPT);
    app.pump_until("Codex's secret card", |rt| rt.find("card-own").is_some());
    past_dwell(&mut app);
    type_text(&mut app.rt, SECRET);
    let id = app.rt.state.session().active_id().cloned().unwrap_or_else(|| panic!("no session"));
    assert!(!app.rt.state.session().has_draft(&id), "a typed secret never counts as an unsent draft");
    let log = app.config.path().join("cli/stdin-codex.log");
    let wire = move || std::fs::read_to_string(&log).unwrap_or_default();
    let before = wire();
    press(&mut app.rt, Key::Enter, SHIFT);
    app.rt.frame(0.0);
    app.quiet();
    assert_eq!(wire(), before, "nothing went to Codex, neither a prompt nor the answer");
    assert!(app.rt.state.session().chat().is_some_and(|c| c.queued().next().is_none()), "no prompt queued");
    assert_eq!((box_text(&app.rt), app.rt.find("card-own").is_some()), (SECRET.to_owned(), true), "the card still waits on its secret");
}

/// The secret trace asking a second question after the token: a secret PIN, or a plain write-in host.
fn two_questions(second_secret: bool) -> Replay {
    let second = if second_secret {
        r#"{"id": "pin", "header": "PIN", "question": "And the PIN?", "isOther": true, "isSecret": true, "options": null}"#
    } else {
        r#"{"id": "host", "header": "Host", "question": "Which host should it deploy to?", "isOther": true, "isSecret": false, "options": null}"#
    };
    secret_question().edit(r#""options": null}], "isBlocking""#, &format!(r#""options": null}}, {second}], "isBlocking""#))
}

fn codex_wire(app: &TestApp) -> String {
    std::fs::read_to_string(app.config.path().join("cli/stdin-codex.log")).unwrap_or_default()
}

#[test]
fn paging_to_another_secret_question_wipes_what_the_box_held_for_the_first() {
    let mut app = seed(two_questions(true)).start();
    first_send(&mut app, QUESTION_PROMPT);
    app.pump_until("the secret card", |rt| rt.find("card-own").is_some());
    past_dwell(&mut app);
    type_text(&mut app.rt, SECRET);
    click(&mut app.rt, "card-next");
    assert!(app.rt.state.session().chat.draft.is_secure(), "the PIN is a secret too");
    assert_eq!(box_text(&app.rt), "", "the token typed for the first question is not the PIN's");
    type_text(&mut app.rt, "4321");
    click(&mut app.rt, "card-previous");
    assert_eq!(box_text(&app.rt), "", "nor is the PIN the token's");
}

#[test]
fn the_draft_from_before_the_card_stays_parked_through_a_plain_second_question() {
    let mut app = seed(two_questions(false).hold("asked", "item/tool/requestUserInput")).start();
    first_send(&mut app, QUESTION_PROMPT);
    app.hold("asked");
    type_text(&mut app.rt, "draft kept");
    app.release("asked");
    app.pump_until("the secret card", |rt| rt.find("card-own").is_some());
    past_dwell(&mut app);
    type_text(&mut app.rt, SECRET);
    enter(&mut app.rt);
    assert!(!app.rt.state.session().chat.draft.is_secure(), "the host question is plain");
    assert_eq!(box_text(&app.rt), "", "the draft is no answer to the host question");
    let before = codex_wire(&app);
    enter(&mut app.rt);
    app.rt.frame(0.0);
    assert_eq!(codex_wire(&app), before, "a bare Enter sends nothing");
    type_text(&mut app.rt, "staging");
    enter(&mut app.rt);
    let want = format!(r#""answers":{{"host":{{"answers":["staging"]}},"language":{{"answers":["{SECRET}"]}}}}"#);
    assert!(ccm_core::timing::poll_until(crate::test_app::NEVER, || codex_wire(&app).contains(&want)), "{}", codex_wire(&app));
    assert!(!codex_wire(&app).contains("draft kept"), "the draft never went to Codex");
    app.pump_until("the card gone and the draft back", |rt| rt.find("chat-card").is_none() && box_text(rt) == "draft kept");
}

/// The recorded withdraw run, the secret question asked once Codex named the queued prompt and before the recorded
/// take-back, held after Codex confirms it so the turn stays open under the card.
fn queued_then_asked() -> Replay {
    let withdraw = r#"{"dir": "ui", "proc": "ui", "input": "withdraw""#;
    let question = serde_json::json!({"dir": "in", "proc": "c", "msg": {"method": "item/tool/requestUserInput", "id": 0, "params": {
        "threadId": "01a25f91-9fd4-78b1-baf4-3191907b18b1", "turnId": "01a25f91-9fe8-7e03-a948-654cd145a47e", "itemId": "call_secret",
        "isBlocking": true, "autoResolutionMs": null,
        "questions": [{"id": "language", "header": "Token", "question": "Paste the deploy token.", "isOther": false, "isSecret": true, "options": null}],
    }}});
    Replay::new("codex-wire/queue-withdraw-0.175.0")
        .edit(withdraw, &format!("{question}\n{withdraw}"))
        .hold("reply", "msg_03b87b3f626e09f9016b1a8386b6b487d090e42c43c07b4011")
}

#[test]
fn a_queued_prompt_edited_while_a_secret_owns_the_box_waits_for_the_card_and_is_never_masked() {
    let mut app = seed(queued_then_asked()).start();
    super::codex_queue::running_on(&mut app, super::codex_queue::SLEEP_4);
    super::codex_queue::queue(&mut app, super::codex_queue::TWO);
    app.pump_until("the secret card", |rt| rt.find("card-own").is_some());
    click(&mut app.rt, "queued-edit");
    app.pump_until("the prompt back from the queue", |rt| super::queued_texts(rt).is_empty());
    app.hold("reply");
    assert!(app.rt.state.session().chat.draft.is_secure());
    assert_eq!(box_text(&app.rt), "", "the edited prompt is not in the masked box");
    past_dwell(&mut app);
    type_text(&mut app.rt, SECRET);
    enter(&mut app.rt);
    let want = format!(r#""answers":{{"language":{{"answers":["{SECRET}"]}}}}"#);
    assert!(ccm_core::timing::poll_until(crate::test_app::NEVER, || codex_wire(&app).contains(&want)), "{}", codex_wire(&app));
    let two = super::codex_queue::TWO;
    app.pump_until("the edited prompt in the plain box", move |rt| rt.find("chat-card").is_none() && box_text(rt) == two);
    assert!(!app.rt.state.session().chat.draft.is_secure());
}

#[test]
fn a_draft_entered_before_the_thread_rekey_survives_the_same_frame_composer_reload() {
    let mut app = seed(secret_question().hold("asked", "item/tool/requestUserInput")).start();
    let minted = first_send(&mut app, QUESTION_PROMPT);
    app.rt.state.shared().hold_events_for_test(true);
    app.hold("asked");
    type_text(&mut app.rt, "draft kept");
    assert_eq!(box_text(&app.rt), "draft kept");
    app.rt.state.shared().hold_events_for_test(false);
    app.pump_until("the new thread id", |rt| rt.state.session().active_id().is_some_and(|id| *id != minted));
    assert_eq!(box_text(&app.rt), "draft kept", "reloading after rekey must use the draft the current frame just stored");
    app.release("asked");
}
