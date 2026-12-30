//! A question Codex asks without waiting (`codex-wire/ask-async-0.180.0`, a real turn): a card over the box while the
//! turn works on, whose option or typed words steer the turn; ✕ closes it and tells Codex nothing; in a session opened
//! again it is still up, and its answer starts the next turn. The transcript shows the question once, and the session
//! reads as waiting for the user, working or not, until it is answered or closed.

use ccm_domain::SessionId;
use ccm_domain::backend::chat::RunState;
use ccm_ui::WindowShell;
use ccm_ui::tokens::glyphs::Status;
use rune::{Key, Mods, Runtime};

use super::codex::{first_send, seed};
use super::{box_text, enter, next_run, past_dwell};
use crate::support::{Replay, Seed, TestApp, click, elements, press, reveal, settle, type_text};
use crate::test_app::fixtures::FIXTURES;

const TRACE: &str = "codex-wire/ask-async-0.180.0";
const ROLLOUT: &str = "codex-wire/ask-async-0.180.0.rollout.jsonl";
/// The rollout's lines through the question's receipt, and all of them.
const ASKED: usize = 19;
const WHOLE: usize = 36;
const PROMPT: &str = "Ask me which color the badge should be, then work on.";
pub(crate) const QUESTION: &str = "Which color should the badge be?";

/// Every `codex app-server` playing the recorded turn, its rollout written as Codex wrote it: up to the question before
/// the command starts, the rest as the turn ends.
pub(crate) fn asking() -> Seed {
    seed(Replay::new(TRACE).part(ROLLOUT, 0..ASKED, "\"commandExecution\"").part(ROLLOUT, ASKED..WHOLE, "turn/completed"))
}

/// The question's card up while the turn's command runs.
pub(crate) fn asked(app: &mut TestApp) {
    first_send(app, PROMPT);
    app.pump_until("Codex's open question", |rt| rt.find("card-option-1").is_some());
    settle(&mut app.rt);
}

/// The recorded call's one question as its arguments spell it, and a free-text one Codex may ask with it.
const ONE: &str = r#"{\"title\":\"Which color should the badge be?\",\"options\":[\"Blue\",\"Green\"]}"#;
const FREE: &str = r#"{\"title\":\"What should it say?\"}"#;

/// A Codex session whose last turn ended on the question, opened again; its host resumes a recorded thread.
pub(crate) fn left_open() -> (Seed, SessionId) {
    left_asking(ONE.to_owned())
}

/// `left_open` with a second question, taking typed words alone, in the same call.
pub(crate) fn left_open_two() -> (Seed, SessionId) {
    left_asking(format!("{ONE},{FREE}"))
}

fn left_asking(questions: String) -> (Seed, SessionId) {
    let resumed = std::fs::read_to_string(format!("{FIXTURES}/codex-wire/resume-queued-0.175.0.jsonl")).unwrap_or_else(|e| panic!("{e}"));
    let opened = resumed.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap_or_else(|e| panic!("{e}")));
    let thread = opened.into_iter().find_map(|r| Some(r.pointer("/msg/result/thread/id")?.as_str()?.to_owned()));
    let thread = thread.unwrap_or_else(|| panic!("a thread"));
    let session = SessionId::new(thread.clone()).unwrap_or_else(|e| panic!("{e}"));
    let probe = Replay::new("codex-wire/model-list-0.175.0");
    let host = Replay::new("codex-wire/resume-queued-0.175.0").flags(&["--proc", "b"]);
    let seed = seed(probe.then(host)).copy(move |root, _| {
        let work = root.join("codex-work");
        let day = root.join("codex/sessions/2026/12/30");
        std::fs::create_dir_all(&work).and_then(|()| std::fs::create_dir_all(&day)).unwrap_or_else(|e| panic!("{e}"));
        let whole = std::fs::read_to_string(format!("{FIXTURES}/{ROLLOUT}")).unwrap_or_else(|e| panic!("{e}"));
        assert!(whole.contains(ONE), "the recorded question");
        let whole = whole.replace(ONE, &questions);
        let lines: Vec<&str> = whole.lines().collect();
        // The turn ended there: its last line follows the question's.
        let kept = [&lines[..ASKED], &lines[WHOLE - 1..]].concat().join("\n") + "\n";
        let kept = kept.replace("01a2c807-56ca-74f1-9aa1-2cac025da388", &thread).replace("/sandbox/work", &work.display().to_string());
        std::fs::write(day.join(format!("rollout-2026-12-30T17-37-34-{thread}.jsonl")), kept).unwrap_or_else(|e| panic!("{e}"));
    });
    (seed, session)
}

pub(crate) fn open_left(app: &mut TestApp, session: &SessionId) {
    let key = format!("session:{}", session.as_str());
    reveal(&mut app.rt, &key);
    click(&mut app.rt, &key);
    app.until_shown(session);
    app.pump_until("the question still open", |rt| rt.find("card-option-1").is_some());
    settle(&mut app.rt);
}

fn wire(app: &TestApp) -> String {
    std::fs::read_to_string(app.config.path().join("cli/stdin-codex.log")).unwrap_or_default()
}

/// The text of each `method` request Codex was sent, once `n` of them were.
fn sent(app: &TestApp, method: &str, n: usize) -> Vec<String> {
    let texts = || -> Vec<String> {
        let lines = wire(app).lines().map(str::to_owned).collect::<Vec<_>>();
        let sent = lines.iter().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).filter(|v| v["method"] == method);
        sent.map(|v| v["params"]["input"][0]["text"].as_str().unwrap_or_default().to_owned()).collect()
    };
    ccm_core::timing::poll_until(crate::test_app::NEVER, || texts().len() >= n);
    texts()
}

fn idle(app: &mut TestApp) {
    app.pump_until("the turn over", |rt| rt.state.session().chat().is_some_and(|c| !c.busy() && c.live.blocks().is_empty()));
    settle(&mut app.rt);
}

/// How often the transcript says `what`.
fn said(rt: &Runtime<WindowShell>, what: &str) -> usize {
    elements(rt).texts_under("main").iter().filter(|t| t.contains(what)).count()
}

#[test]
fn a_question_codex_does_not_wait_on_is_a_card_beside_the_running_turn_and_its_option_steers_it() {
    let mut app = asking().start();
    asked(&mut app);
    let tree = elements(&app.rt);
    assert!(app.rt.state.session().chat().is_some_and(|c| c.run == RunState::Running), "the turn works on");
    assert!(tree.texts_under("chat-card").contains(&"Codex asks · still working"), "{:?}", tree.texts_under("chat-card"));
    assert!(tree.has("ask-posted") && tree.has("card-close"));
    assert_eq!(said(&app.rt, "request_user_input_async:"), 0, "no raw call's row");

    past_dwell(&mut app);
    click(&mut app.rt, "card-option-1");
    assert_eq!(sent(&app, "turn/steer", 1), ["Green"]);
    app.pump_until("the card gone", |rt| rt.find("chat-card").is_none());
    idle(&mut app);
    let tree = elements(&app.rt);
    assert!(app.rt.find("chat-card").is_none(), "answered in the transcript too");
    assert_eq!(tree.texts_under("ask-posted").iter().filter(|t| **t == QUESTION).count(), 1, "the question once, as its block");
    assert_eq!(elements(&app.rt).texts_under("main").iter().filter(|t| **t == "You chose Green.").count(), 1);
    assert_eq!(wire(&app).matches("\"method\":\"turn/start\"").count(), 1, "one turn took both");
}

#[test]
fn typed_words_answer_it_and_enter_in_an_empty_box_takes_the_first_option() {
    for (typed, want) in [("teal, if you can", "teal, if you can"), ("", "Blue")] {
        let mut app = asking().start();
        asked(&mut app);
        past_dwell(&mut app);
        click(&mut app.rt, "composer");
        type_text(&mut app.rt, typed);
        enter(&mut app.rt);
        assert_eq!(sent(&app, "turn/steer", 1), [want]);
        app.pump_until("the card gone and the box empty", |rt| rt.find("chat-card").is_none() && box_text(rt).is_empty());
    }
}

#[test]
fn closing_it_tells_codex_nothing_and_the_box_is_a_plain_box_again() {
    let mut app = asking().start();
    asked(&mut app);
    click(&mut app.rt, "card-close");
    settle(&mut app.rt);
    assert!(app.rt.find("chat-card").is_none());
    assert!(elements(&app.rt).has("ask-posted"), "the transcript keeps it");
    app.quiet();
    assert!(!wire(&app).contains("turn/steer") && !wire(&app).contains("turn/interrupt"), "{}", wire(&app));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Green");
    enter(&mut app.rt);
    assert_eq!(sent(&app, "turn/steer", 1), ["Green"], "an ordinary steer, with no dwell to wait out");
}

#[test]
fn a_draft_stays_when_an_option_is_picked_on_the_card() {
    let mut app = asking().start();
    asked(&mut app);
    past_dwell(&mut app);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "for later");
    click(&mut app.rt, "card-option-0");
    assert_eq!(sent(&app, "turn/steer", 1), ["Blue"]);
    app.pump_until("the card gone", |rt| rt.find("chat-card").is_none());
    assert_eq!(box_text(&app.rt), "for later");
}

#[test]
fn a_session_opened_again_still_asks_and_the_answer_starts_the_next_turn() {
    let (seed, session) = left_open();
    let mut app = seed.start();
    open_left(&mut app, &session);
    assert!(elements(&app.rt).texts_under("chat-card").contains(&"Codex asks"), "nothing runs");
    past_dwell(&mut app);
    click(&mut app.rt, "composer");
    press(&mut app.rt, Key::Down, Mods::default());
    enter(&mut app.rt);
    assert_eq!(sent(&app, "turn/start", 1), ["Green"]);
    app.pump_until("the card gone", |rt| rt.find("chat-card").is_none());
}

#[test]
fn several_questions_are_answered_one_by_one_and_go_together() {
    let (seed, session) = left_open_two();
    let mut app = seed.start();
    open_left(&mut app, &session);
    past_dwell(&mut app);
    click(&mut app.rt, "card-option-1");
    settle(&mut app.rt);
    assert!(elements(&app.rt).texts_under("chat-card").contains(&"What should it say?"), "the next question");
    assert!(!wire(&app).contains("turn/start"), "nothing goes before the last answer");
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "beta");
    enter(&mut app.rt);
    assert_eq!(sent(&app, "turn/start", 1), ["> Which color should the badge be?\nGreen\n\n> What should it say?\nbeta"]);
    app.pump_until("the card gone and the box empty", |rt| rt.find("chat-card").is_none() && box_text(rt).is_empty());
}

/// The dot `session`'s row draws, and what the session does beneath it.
fn dots(app: &TestApp, session: &SessionId) -> (String, Status) {
    let s = app.rt.state.session();
    let row = s.data().row(session).unwrap_or_else(|| panic!("listed"));
    let drawn = elements(&app.rt).label_in(&format!("session:{}", session.as_str()), "status").unwrap_or_default().to_owned();
    (drawn, s.work_status(row))
}

fn until_dot(app: &mut TestApp, session: &SessionId, want: &str) {
    let key = format!("session:{}", session.as_str());
    app.pump_until("the row's dot", |rt| elements(rt).label_in(&key, "status") == Some(want));
}

#[test]
fn the_session_reads_waiting_while_it_works_and_running_again_once_answered() {
    let mut app = asking().start();
    asked(&mut app);
    let session = app.rt.state.session().active_id().cloned().unwrap_or_else(|| panic!("shown"));
    until_dot(&mut app, &session, "waiting for you");
    assert_eq!(dots(&app, &session).1, Status::Running, "its turn runs on");
    past_dwell(&mut app);
    click(&mut app.rt, "card-option-1");
    app.pump_until("answered", |rt| {
        let s = rt.state.session();
        s.data().row(&session).is_some_and(|r| !s.asks(r))
    });
    idle(&mut app);
    assert_ne!(dots(&app, &session).0, "waiting for you");
}

#[test]
fn a_question_left_open_reads_waiting_unopened_and_a_close_outlives_the_app() {
    let (seed, session) = left_open();
    let mut app = seed.start();
    until_dot(&mut app, &session, "waiting for you");
    assert_ne!(dots(&app, &session).1, Status::Waiting, "nothing runs, so a workspace holding it still archives");
    open_left(&mut app, &session);
    until_dot(&mut app, &session, "waiting for you");
    click(&mut app.rt, "card-close");
    until_dot(&mut app, &session, "idle");
    let meta = app.config.meta_json();
    let kept =
        ccm_core::timing::poll_until(crate::test_app::NEVER, || std::fs::read_to_string(&meta).is_ok_and(|m| m.contains("closed_asks")));
    assert!(kept, "the close is saved");

    let mut next = next_run(&app, left_open().0).start();
    let key = format!("session:{}", session.as_str());
    reveal(&mut next.rt, &key);
    click(&mut next.rt, &key);
    next.until_shown(&session);
    next.pump_until("the question in the transcript", |rt| elements(rt).has("ask-posted"));
    next.quiet();
    assert!(next.rt.find("chat-card").is_none(), "closed for good");
    assert_eq!(dots(&next, &session).0, "idle");
}
