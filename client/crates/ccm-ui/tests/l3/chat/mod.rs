//! The chat pane's state through the app: the box's keys on the real input path (the dock's field), the app-wide fold
//! two windows share, the request lock's single flight, the stores a restart reads back and the transcript's live tail.

mod activity;
mod agy;
mod answers;
mod box_keys;
mod cards;
mod controls;
mod dock;
mod drafts;
mod focus;
mod handover;
mod images;
mod keys;
mod live;
mod menus;
mod models;
mod queue;
mod restart;
mod returns;
mod send;
mod short;
mod ultracode;
mod windows;

use std::sync::Arc;
use std::time::Duration;

use ccm_core::timing::FAKE_SCENARIO_START;
use ccm_core::{Command, FakeBackend};
use ccm_domain::SessionId;
use ccm_domain::backend::chat::{ChatCommand, PromptId};
use ccm_domain::backend::request::RequestAnswer;
use ccm_ui::State;
use rune::{Key, KeyEvent, Mods, Runtime};

use crate::support::{click, press, sent, settle};

/// Every chat command sent so far, oldest first, with its session.
pub fn chats(backend: &FakeBackend) -> Vec<(SessionId, ChatCommand)> {
    sent(backend, |c| match c {
        Command::Chat { session, command, .. } => Some((session, command)),
        _ => None,
    })
}

/// How many chat commands `pick` matches.
pub fn count(backend: &FakeBackend, pick: impl Fn(&ChatCommand) -> bool) -> usize {
    chats(backend).iter().filter(|(_, c)| pick(c)).count()
}

pub fn sends(backend: &FakeBackend) -> Vec<String> {
    chats(backend)
        .into_iter()
        .filter_map(|(_, c)| match c {
            ChatCommand::Send { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

/// Every prompt a Withdraw asked back, oldest first.
pub fn withdrawn(backend: &FakeBackend) -> Vec<PromptId> {
    chats(backend).into_iter().filter_map(|(_, c)| if let ChatCommand::Withdraw { prompt } = c { Some(prompt) } else { None }).collect()
}

/// The focus key of `prompt`'s queue row.
pub fn row(prompt: &PromptId) -> String {
    ccm_ui::state::chat::queue_row(prompt)
}

/// The fake backend on scenario `name`.
pub fn scenario(name: &str) -> Arc<FakeBackend> {
    FakeBackend::scenario(name).map(Arc::new).unwrap_or_else(|| panic!("no {name}"))
}

/// The first `Answer` sent, if any.
pub fn answer_sent(backend: &FakeBackend) -> Option<RequestAnswer> {
    chats(backend).into_iter().find_map(|(_, c)| if let ChatCommand::Answer { answer, .. } = c { Some(answer) } else { None })
}

/// How many `Answer`s went out.
pub fn answers(backend: &FakeBackend) -> usize {
    count(backend, |c| matches!(c, ChatCommand::Answer { .. }))
}

/// The text of the element keyed `key`, as drawn now.
pub fn text_of(rt: &Runtime<State>, key: &str) -> Option<String> {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting).and_then(|e| e.text)
}

/// A press on `child` inside `scope`, then past the double-click interval so the next press is a press of its own.
pub fn click_in(rt: &mut Runtime<State>, scope: &str, child: &str) {
    let [x, y, w, h] = crate::support::rect_in(rt, scope, child);
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(rt.double_click_interval + 0.01);
}

/// Frames until `done` holds (the fake's host runs on its own thread), never a sleep.
pub fn until(rt: &mut Runtime<State>, what: &str, done: impl Fn(&Runtime<State>) -> bool) {
    for _ in 0..10_000 {
        if done(rt) {
            return;
        }
        rt.frame(0.0);
    }
    panic!("never: {what}");
}

/// A 48×32 PNG, as pasted, and the path of one dropped from disk.
pub const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAADAAAAAgCAIAAADbtmxLAAAAR0lEQVR42mOIWPYfK6p73o4V0Vo9w6iDRh006qAR56CBshiX+lEHjTpo1EEjz0GjJfWog0YdNOqg0fbQaNUx6qBRB41wBwEA7O67prJEjSgAAAAASUVORK5CYII=";
pub const SHOT: &str = "/fake/shots/board.png";

/// Frames until the box holds `n` attachments (a dropped file is read on the backend's thread).
pub fn attached(rt: &mut Runtime<State>, n: usize) {
    until(rt, &format!("{n} attachments in the box"), |rt| rt.state.chat.attachments.len() == n);
}

/// A memory clipboard the window reads on ⌘V: a headless runtime answers no paste request without one.
pub fn clipboard(rt: &mut Runtime<State>) -> rune::clipboard::MemoryClipboard {
    let board = rune::clipboard::memory();
    rt.use_clipboard(&board);
    board
}

/// The texts of the prompts queued behind the shown session's turn, oldest first.
pub fn queued_texts(rt: &Runtime<State>) -> Vec<String> {
    rt.state.chat().map(|c| c.queued().map(|p| p.text.clone()).collect()).unwrap_or_default()
}

/// A CLI that died mid-turn.
pub fn crash() -> ccm_domain::backend::chat::HostExit {
    ccm_domain::backend::chat::HostExit {
        code: Some(134),
        stderr_tail: vec!["abort".into()],
        closed: false,
        at_start: false,
        during_turn: true,
    }
}

/// ⌥P.
pub fn option_p(rt: &mut Runtime<State>) {
    press(rt, Key::Text("p".into()), Mods { alt: true, ..Mods::default() });
}

/// How many Stops went out.
pub fn stops(backend: &FakeBackend) -> usize {
    count(backend, |c| *c == ChatCommand::Stop)
}

/// The listed session whose host runs: a scenario's mid-turn one.
pub fn hosted(rt: &Runtime<State>) -> SessionId {
    let Some(row) = rt.state.rows().iter().find(|r| rt.state.activity(&r.id).is_some()) else { panic!("no session runs a host") };
    row.id.clone()
}

/// Shows `id` in `rt` and puts the caret in its box.
pub fn show(rt: &mut Runtime<State>, id: &SessionId) {
    crate::transcript::open(rt, id.as_str());
    click(rt, "composer");
    settle(rt);
}

pub fn box_text(rt: &Runtime<State>) -> String {
    rt.state.chat.draft.text.clone()
}

pub fn enter(rt: &mut Runtime<State>) {
    press(rt, Key::Enter, Mods::default());
}

/// A key as Rune delivers it, without running a frame: several in a row land in one frame.
pub fn queue_key(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent { key, mods: Mods::default() });
}

/// Waits (on the fake's own clock and condvar, never a sleep) until `id`'s host has nothing in flight, then lets the
/// app take in what it said.
pub fn settled(backend: &FakeBackend, rt: &mut Runtime<State>, id: &SessionId) -> String {
    let Some(point) = backend.hooks().wait_settled(id, FAKE_SCENARIO_START) else { panic!("{id}'s host never settled") };
    rt.frame(0.0);
    rt.frame(0.0);
    point
}

/// Waits until `id`'s host parks at `point`, then lets the app take in what it said.
pub fn parked(backend: &FakeBackend, rt: &mut Runtime<State>, id: &SessionId, point: &str) {
    if !backend.hooks().wait_parked(id, point, FAKE_SCENARIO_START) {
        panic!("{id}'s host never parked at {point}");
    }
    rt.frame(0.0);
    rt.frame(0.0);
}

/// What `on_quit` does before the backend stops (`on_quit` itself also arms Rune's exit deadline, which outside a
/// headless run would end this test binary).
pub fn quit(rt: &mut Runtime<State>) {
    rt.update(|s, _| {
        s.chat_closing();
        s.shutdown();
    });
}

/// Past the card's arrival dwell on the backend's clock.
pub fn past_dwell(backend: &FakeBackend, rt: &mut Runtime<State>) {
    let dwell = Duration::from_millis(ccm_domain::machines::request::ARRIVAL_DWELL_MS + 1);
    backend.advance_clock(i64::try_from(dwell.as_millis()).unwrap_or(i64::MAX));
    rt.frame(0.0);
}
