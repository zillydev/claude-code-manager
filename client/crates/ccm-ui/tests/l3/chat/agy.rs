//! Antigravity through the pane: an `interaction_` choice and a `qN`/`qN_other` form answered end to end (the
//! `Answer` the box sends and the wire payload the driver writes for it), a turn agy ends on `end_turn` over an
//! upstream error drawn as a failed reply, a steer counted on the activity row, background work after the turn, and an
//! agy older than 1.5 holding a mid-turn prompt in the queue until its turn ends. A prompt draws once while its turn
//! runs, on a new session agy renamed and on a follow-up alike, once its user step is on disk. A live tool call heads
//! its card with its input, as the file will.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::hooks::{LIVE, SETTLE, STREAM};
use ccm_core::fake::{Beat, DriverScript, Reply};
use ccm_domain::backend::chat::{ChatCommand, TurnFailure};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestCard};
use ccm_domain::backend::transcript::TurnKind;
use ccm_domain::machines::request::{AnswerPayload, FormValue, payload};
use ccm_domain::{Provider, SessionId};
use ccm_ui::State;
use ccm_ui::state::transcript::RowKind;
use ccm_ui::state::transcript::live::LiveRow;
use rune::{Key, Mods, Runtime};

use super::{answer_sent, scenario, text_of, until};
use super::{enter, hosted, parked, past_dwell, sends, settled, show};
use crate::session_rows::ns;
use crate::support::{SHIFT, click, data, elements, press, runtime_on, settle, sid, type_text};

/// The card on screen, as the driver will encode the answer against it.
fn head_card(rt: &Runtime<State>) -> RequestCard {
    let Some(card) = rt.state.chat().and_then(|c| c.lock.head().map(|(card, _)| card.clone())) else { panic!("no card") };
    card
}

fn digit(rt: &mut Runtime<State>, n: char) {
    press(rt, Key::Text(n.to_string()), Mods::default());
}

fn chose(values: &[&str]) -> Answer {
    Answer { chosen: values.iter().map(|v| (*v).to_owned()).collect(), typed: None }
}

#[test]
fn an_interaction_choice_goes_out_as_the_option_agy_selected() {
    let backend = scenario("agy-interaction-question");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x601)));
    past_dwell(&backend, &mut rt);
    let card = head_card(&rt);
    press(&mut rt, Key::Down, Mods::default());
    press(&mut rt, Key::Down, Mods::default());
    enter(&mut rt);
    let solid = RequestAnswer::Answers { answers: vec![("interaction_choose_framework".to_owned(), chose(&["opt_solid"]))] };
    assert_eq!(answer_sent(&backend), Some(solid.clone()), "↓↓ then Enter from the box");
    assert_eq!(payload(&card, &solid), Ok(AnswerPayload::AgySelected { option: "opt_solid".into() }));
    assert!(sends(&backend).is_empty());
}

#[test]
fn a_form_goes_out_with_each_write_in_under_its_other_field() {
    let backend = scenario("agy-elicitation-form");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x701)));
    past_dwell(&backend, &mut rt);
    let card = head_card(&rt);
    // q1 written in from the box, q2 ticked on the focused card, q10 picked by its number.
    type_text(&mut rt, "canary");
    enter(&mut rt);
    press(&mut rt, Key::Tab, SHIFT);
    digit(&mut rt, '3');
    digit(&mut rt, '1');
    enter(&mut rt);
    assert_eq!(answer_sent(&backend), None, "two parts of three");
    digit(&mut rt, '2');
    let answers = [
        ("q1".to_owned(), Answer { chosen: Vec::new(), typed: Some("canary".into()) }),
        ("q2".to_owned(), chose(&["smoke test", "lint"])),
        ("q10".to_owned(), chose(&["team lead"])),
    ];
    let Some(sent) = answer_sent(&backend) else { panic!("the form went out") };
    let RequestAnswer::Answers { answers: got } = &sent else { panic!("{sent:?}") };
    let order = |a: &Answer| {
        let mut chosen = a.chosen.clone();
        chosen.sort();
        (chosen, a.typed.clone())
    };
    let keys: Vec<_> = got.iter().map(|(k, a)| (k.clone(), order(a))).collect();
    assert_eq!(keys, answers.iter().map(|(k, a)| (k.clone(), order(a))).collect::<Vec<_>>());
    let content = vec![
        ("q1_other".to_owned(), FormValue::Text("canary".into())),
        ("q2".to_owned(), FormValue::List(vec!["lint".into(), "smoke test".into()])),
        ("q10".to_owned(), FormValue::Text("team lead".into())),
    ];
    assert_eq!(payload(&card, &sent), Ok(AnswerPayload::AgyFormAccept { content }), "ticks in option order, write-in as _other");
    assert!(sends(&backend).is_empty(), "the write-in went to the card, not out as a prompt");
}

#[test]
fn a_turn_agy_ends_on_end_turn_over_an_upstream_error_shows_a_failed_reply() {
    let mut d = data("error-states");
    let id = sid(&ns(0x904));
    let failure = TurnFailure {
        kind: "unknown".into(),
        status: None,
        message: "The model's API returned an error.".into(),
        resets_at: None,
        action_url: None,
        prompts: Vec::new(),
        texts: Vec::new(),
        stop_reason: Some("end_turn".into()),
        limit: None,
    };
    let reply = Reply::new(vec![Beat::thinking("Let me start on that."), Beat::Fail(failure)]);
    d.scripts.insert(id.clone(), DriverScript::agy(vec![reply]));
    let backend = Arc::new(FakeBackend::from_data(d));
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &id);
    settle(&mut rt);
    assert_eq!(elements(&rt).text_in("chat-notice", "text"), Some("This reply failed."));
    assert_eq!(text_of(&rt, "notice-detail").as_deref(), Some("The model's API returned an error."));
    assert!(elements(&rt).has("notice-retry") && elements(&rt).has("notice-dismiss"));
}

#[test]
fn a_prompt_sent_while_agy_replies_steers_in_and_the_activity_row_counts_it() {
    let backend = scenario("agy-streaming");
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    assert!(rt.state.chat_steers(), "agy 1.5 takes a prompt mid-turn");
    assert_eq!(elements(&rt).label("chat-action"), Some("Stop (Esc)"));
    type_text(&mut rt, "Also cover the edge cases.");
    assert_eq!(elements(&rt).label("chat-action"), Some("Steer (Enter)"));
    enter(&mut rt);
    assert_eq!(sends(&backend), ["Also cover the edge cases."]);
    until(&mut rt, "the steer is taken", |rt| rt.state.chat_steered().is_some());
    settle(&mut rt);
    assert_eq!(text_of(&rt, "activity-steered").as_deref(), Some(" · 1 message steered in"));
    assert!(rt.state.chat_queued().is_empty(), "a steered prompt waits in no queue");
}

#[test]
fn background_work_after_an_agy_turn_shows_on_the_activity_row_and_keeps_the_dot_running_until_it_ends() {
    let backend = scenario("agy-detached");
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = sid(&ns(0xe01));
    show(&mut rt, &id);
    settle(&mut rt);
    let phrase = |rt: &Runtime<State>| text_of(rt, "activity-phrase");
    let dot = |rt: &Runtime<State>| elements(rt).label_in(&format!("session:{}", ns(0xe01)), "status").map(str::to_owned);
    assert_eq!(phrase(&rt).as_deref(), Some("Antigravity is working in the background"));
    assert!(rt.state.chat().is_some_and(|c| !c.busy()), "the turn itself has ended");
    assert_eq!(dot(&rt).as_deref(), Some("running"), "the work dies with the CLI, so the session still runs");
    backend.hooks().release(&id, "detached");
    settled(&backend, &mut rt, &id);
    until(&mut rt, "the background work's end", |rt| phrase(rt).as_deref() != Some("Antigravity is working in the background"));
    until(&mut rt, "the dot's rest", |rt| dot(rt).as_deref() == Some("idle"));
}

#[test]
fn an_old_agy_holds_a_prompt_sent_mid_turn_in_the_queue_until_its_turn_ends() {
    let backend = scenario("agy-old");
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = sid(&ns(0xe11));
    show(&mut rt, &id);
    assert!(!rt.state.chat_steers(), "agy 1.4.9 cannot be steered");
    type_text(&mut rt, "Then update the docs.");
    assert_eq!(elements(&rt).label("chat-action"), Some("Queue (Enter)"));
    enter(&mut rt);
    settle(&mut rt);
    let queued: Vec<String> = rt.state.chat_queued().into_iter().map(|q| q.text).collect();
    assert_eq!(queued, ["Then update the docs."], "held in the tray");
    assert!(rt.state.chat_steered().is_none());
    assert_eq!(rt.state.chat().map(|c| c.withdrawable().len()), Some(1), "the held prompt is ↑'s to take back");
    backend.hooks().release(&id, STREAM);
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    assert!(rt.state.chat_queued().is_empty(), "its own turn took it");
    let prompts = rt.state.transcript().map(|t| {
        t.turns.iter().any(
            |turn| matches!(&turn.kind, ccm_domain::backend::transcript::TurnKind::User { text, .. } if text == "Then update the docs."),
        )
    });
    assert_eq!(prompts, Some(true), "its turn is in the file");
}

#[test]
fn up_in_an_empty_box_takes_back_the_prompt_an_old_agy_holds() {
    let backend = scenario("agy-old");
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = sid(&ns(0xe11));
    show(&mut rt, &id);
    type_text(&mut rt, "Then update the docs.");
    enter(&mut rt);
    settle(&mut rt);
    press(&mut rt, Key::Up, Mods::default());
    settle(&mut rt);
    let withdraws = super::count(&backend, |c| matches!(c, ChatCommand::Withdraw { .. }));
    assert_eq!(withdraws, 1, "↑ asks the held prompt back, not recall");
    assert_eq!(super::box_text(&rt), "Then update the docs.");
    assert!(rt.state.chat_queued().is_empty());
}

/// How many times `text` draws as a prompt: settled user turns plus live prompt rows.
fn drawn_prompts(rt: &Runtime<State>, text: &str) -> usize {
    let tv = rt.state.transcript_view();
    let turns = tv.turns();
    let settled = tv
        .rows()
        .iter()
        .filter(|r| matches!(r.kind, RowKind::Turn(_)) && matches!(&turns[r.turn].kind, TurnKind::User { text: t, .. } if t == text));
    let live = tv.live_rows().iter().filter(|r| matches!(&r.kind, RowKind::Live(LiveRow::Prompt { text: t }) if t == text));
    settled.count() + live.count()
}

/// A new Agy session in `core` (agy renames it on its first send), shown with the caret in its box.
fn new_agy_session(rt: &mut Runtime<State>) -> SessionId {
    rt.update(|s, _| s.new_session(Provider::Agy, "/fake/code/core"));
    settle(rt);
    let Some(minted) = rt.state.active_id().cloned() else { panic!("the new session shows") };
    click(rt, "composer");
    minted
}

/// Sends `text` and waits for the turn's first block to park mid-stream, its user step on disk.
fn send_parked_mid_stream(backend: &FakeBackend, rt: &mut Runtime<State>, minted: &SessionId, text: &str) {
    backend.hooks().hold(minted, STREAM);
    type_text(rt, text);
    enter(rt);
    parked(backend, rt, minted, STREAM);
    settle(rt);
}

#[test]
fn a_new_agy_sessions_first_prompt_and_a_follow_up_with_its_text_draw_once_while_their_turns_run() {
    let backend = Arc::new(FakeBackend::from_data(data("agy-rekey")));
    let mut rt = runtime_on(Arc::clone(&backend));
    let minted = new_agy_session(&mut rt);
    send_parked_mid_stream(&backend, &mut rt, &minted, "Start fresh.");
    assert!(rt.state.active_id().is_some_and(|id| *id != minted), "the window follows the rename");
    assert_eq!(drawn_prompts(&rt, "Start fresh."), 1, "the step on disk and the live prompt are one");
    backend.hooks().release(&minted, STREAM);
    settled(&backend, &mut rt, &minted);
    settle(&mut rt);
    assert_eq!(drawn_prompts(&rt, "Start fresh."), 1, "settled");
    send_parked_mid_stream(&backend, &mut rt, &minted, "Start fresh.");
    assert_eq!(drawn_prompts(&rt, "Start fresh."), 2, "the follow-up draws once, beside the first turn's step");
    backend.hooks().release(&minted, STREAM);
    settled(&backend, &mut rt, &minted);
}

#[test]
fn a_transcript_opened_on_a_shown_step_hands_its_live_prompt_over() {
    let backend = Arc::new(FakeBackend::from_data(data("agy-rekey")));
    let mut rt = runtime_on(Arc::clone(&backend));
    let minted = new_agy_session(&mut rt);
    backend.hooks().hold(&minted, LIVE);
    type_text(&mut rt, "Start fresh.");
    enter(&mut rt);
    parked(&backend, &mut rt, &minted, LIVE);
    crate::transcript::open(&mut rt, ns(0xe21).as_str());
    backend.hooks().hold(&minted, STREAM);
    backend.hooks().release(&minted, LIVE);
    parked(&backend, &mut rt, &minted, STREAM);
    let Some(renamed) = rt.state.data().rekeyed.get(&minted).cloned() else { panic!("agy renamed the session") };
    show(&mut rt, &renamed);
    assert_eq!(rt.state.chat().map(|c| c.live.prompts().len()), Some(0), "the open handed the prompt over");
    assert_eq!(drawn_prompts(&rt, "Start fresh."), 1);
    backend.hooks().release(&minted, STREAM);
    settled(&backend, &mut rt, &minted);
}

#[test]
fn a_live_agy_tool_call_heads_its_card_with_its_input_and_keeps_it_when_the_file_takes_over() {
    let mut d = data("agy-streaming");
    let id = sid(&ns(0x301));
    let reply = Reply::new(vec![Beat::tool("manage_task", r#"{"Action":"list"}"#, "No tasks."), Beat::text("Nothing runs.")]);
    d.scripts.insert(id.clone(), DriverScript::agy(vec![reply]));
    d.live[0].hold = vec![SETTLE.into()];
    let backend = Arc::new(FakeBackend::from_data(d));
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &id);
    parked(&backend, &mut rt, &id, SETTLE);
    settle(&mut rt);
    let tv = rt.state.transcript_view();
    let live = tv.live_rows().iter().find_map(|r| match &r.kind {
        RowKind::Live(LiveRow::Reply { blocks, .. }) => blocks.iter().find(|b| b.tool.as_deref() == Some("manage_task")).cloned(),
        _ => None,
    });
    assert!(live.is_some_and(|b| b.done && b.text == r#"{"Action":"list"}"#), "the call is live, its input in: {:?}", tv.live_rows());
    assert_eq!(text_of(&rt, "tool-name").as_deref(), Some("manage_task:"));
    assert_eq!(text_of(&rt, "tool-summary").as_deref(), Some("list"));
    backend.hooks().release(&id, SETTLE);
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    assert_eq!(text_of(&rt, "tool-summary").as_deref(), Some("list"), "the settled row heads it the same");
}
