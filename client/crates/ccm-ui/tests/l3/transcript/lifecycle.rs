//! I1: one open per window. Showing a session opens a fresh view and closes the last; a rekeyed session is followed to
//! its new id in a fresh view; nothing shown, a deleted session and the window's close close it; an event for any other
//! view, or another window's, never lands here.

use std::sync::{Arc, Mutex, PoisonError};

use ccm_core::fake::SESSION_IDS;
use ccm_core::{Backend, Command, DataPaths, Event, FakeBackend, Waker};
use ccm_domain::backend::transcript::TranscriptDelta;
use ccm_ui::state::WindowEvent;
use ccm_ui::state::on_close;

use super::{drawn_rows, open, user};
use crate::support::{frames, runtime_for, runtime_on, second_window, sent, sid};

fn opens(backend: &FakeBackend) -> Vec<(u64, String)> {
    sent(backend, |c| match c {
        Command::OpenTranscript { view, session, branch: None } => Some((view, session.to_string())),
        _ => None,
    })
}

fn closes(backend: &FakeBackend) -> Vec<u64> {
    sent(backend, |c| match c {
        Command::CloseTranscript { view } => Some(view),
        _ => None,
    })
}

#[test]
fn showing_a_session_opens_a_fresh_view_and_closes_the_last() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    open(&mut rt, SESSION_IDS[0]);
    let first = opens(&backend);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].1, SESSION_IDS[0]);
    assert_eq!(rt.state.transcript().map(|t| t.session.to_string()).as_deref(), Some(SESSION_IDS[0]));
    assert!(!drawn_rows(&rt).is_empty(), "its turns draw");
    open(&mut rt, SESSION_IDS[1]);
    let both = opens(&backend);
    assert_eq!(both.len(), 2);
    assert!(both[1].0 > both[0].0, "a fresh view number");
    assert_eq!(closes(&backend), [both[0].0], "the last view closes");
    assert_eq!(rt.state.transcript_view().view(), Some(both[1].0));
    open(&mut rt, SESSION_IDS[1]);
    assert_eq!(opens(&backend).len(), 2, "showing the same session again opens nothing");
    rt.update(on_close);
    assert_eq!(closes(&backend), [both[0].0, both[1].0], "the window's close closes its view");
}

#[test]
fn an_answer_for_a_closed_view_drops_and_the_live_one_lands() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    open(&mut rt, SESSION_IDS[0]);
    let old = rt.state.transcript_view().view().unwrap_or_else(|| panic!("a view"));
    let Some(stale) = rt.state.transcript().cloned() else { panic!("a transcript") };
    open(&mut rt, SESSION_IDS[1]);
    let live = rt.state.transcript_view().view().unwrap_or_else(|| panic!("a view"));
    let key = rt.state.key().clone();
    let shared = Arc::clone(rt.state.shared());
    shared.deliver(&key, WindowEvent::Transcript { view: old, transcript: Box::new(stale) });
    let delta = TranscriptDelta { from: 0, turns: vec![user("x", "from the old view")], ..TranscriptDelta::default() };
    shared.deliver(&key, WindowEvent::TranscriptDelta { view: old, delta });
    rt.frame(0.0);
    assert_eq!(rt.state.transcript().map(|t| t.session.to_string()).as_deref(), Some(SESSION_IDS[1]));
    assert_eq!(rt.state.transcript_view().view(), Some(live));
    assert!(rt.state.transcript().is_some_and(|t| t.turns.iter().all(|t| t.uuid != "x")));
}

#[test]
fn each_window_hears_only_its_own_view() {
    let backend = Arc::new(FakeBackend::new());
    let mut main = runtime_on(Arc::clone(&backend));
    let (_, mut other) = second_window(&main, None);
    open(&mut main, SESSION_IDS[0]);
    open(&mut other, SESSION_IDS[2]);
    frames(&mut [&mut main, &mut other]);
    assert_eq!(main.state.transcript().map(|t| t.session.to_string()).as_deref(), Some(SESSION_IDS[0]));
    assert_eq!(other.state.transcript().map(|t| t.session.to_string()).as_deref(), Some(SESSION_IDS[2]));
    assert_ne!(main.state.transcript_view().view(), other.state.transcript_view().view());
}

#[test]
fn a_deleted_session_closes_its_view() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    open(&mut rt, SESSION_IDS[2]);
    let view = rt.state.transcript_view().view();
    backend.send(Command::Delete { sessions: vec![sid(SESSION_IDS[2])] });
    for _ in 0..4 {
        rt.frame(0.0);
    }
    assert_eq!(rt.state.active_id(), None);
    assert!(rt.state.transcript().is_none() && rt.state.transcript_view().view().is_none());
    assert_eq!(closes(&backend), view.into_iter().collect::<Vec<_>>());
}

/// The fake with events a test queues beside its own, for an event no command of the fake's answers with.
struct Queued {
    fake: Arc<FakeBackend>,
    extra: Mutex<Vec<Event>>,
}

impl Backend for Queued {
    fn add_waker(&self, waker: Waker) {
        self.fake.add_waker(waker);
    }
    fn send(&self, command: Command) {
        self.fake.send(command);
    }
    fn drain(&self) -> Vec<Event> {
        let mut events = self.fake.drain();
        events.append(&mut self.extra.lock().unwrap_or_else(PoisonError::into_inner));
        events
    }
    fn guard(&self, window: Option<&str>) -> ccm_domain::CloseDecision {
        self.fake.guard(window)
    }
    fn now_ms(&self) -> i64 {
        self.fake.now_ms()
    }
    fn utc_offset_min(&self, at_ms: i64) -> i32 {
        self.fake.utc_offset_min(at_ms)
    }
    fn paths(&self) -> Option<DataPaths> {
        self.fake.paths()
    }
    fn shutdown(&self) {
        self.fake.shutdown();
    }
}

#[test]
fn a_rekeyed_session_closes_its_view_and_opens_one_for_its_new_id() {
    let fake = Arc::new(FakeBackend::new());
    let queued = Arc::new(Queued { fake: Arc::clone(&fake), extra: Mutex::new(Vec::new()) });
    let mut rt = runtime_for(ccm_ui::app(Arc::clone(&queued) as Arc<dyn Backend>));
    open(&mut rt, SESSION_IDS[2]);
    let Some(old) = rt.state.transcript_view().view() else { panic!("a view") };
    let (from, to) = (sid(SESSION_IDS[2]), sid(SESSION_IDS[0]));
    queued.extra.lock().unwrap_or_else(PoisonError::into_inner).push(Event::SessionRekeyed { from, to: to.clone() });
    for _ in 0..4 {
        rt.frame(0.0);
    }
    assert_eq!(rt.state.active_id(), Some(&to));
    let Some(new) = rt.state.transcript_view().view() else { panic!("a view for the new id") };
    assert_ne!(new, old, "a fresh view");
    assert_eq!(closes(&fake), [old], "the old id's view closes");
    assert_eq!(opens(&fake).last(), Some(&(new, SESSION_IDS[0].to_owned())), "the new id opens in it");
    assert_eq!(rt.state.transcript().map(|t| t.session.clone()), Some(to));
}

/// A turn with no uuid (a system line, as the real store gives one) is keyed by its index, which recurs from one
/// session to the next; its row's memo version names its content, so the next session's row never shows the last's.
#[test]
fn a_keyless_turn_draws_its_own_text_in_the_next_session() {
    let mut d = crate::support::data("idle");
    for (n, id) in SESSION_IDS[..2].iter().enumerate() {
        let note = |text: String| {
            let mut t = super::turn("", ccm_domain::backend::transcript::TurnKind::System { text });
            (t.uuids, t.fork_uuid) = (vec![], None);
            t
        };
        if let Some(t) = d.transcripts.get_mut(&sid(id)) {
            t.turns = vec![user(&format!("u{n}"), "Hi."), note(format!("note from session {n}"))];
        }
    }
    let (_b, mut rt) = super::opened(d, SESSION_IDS[0], ccm_ui::tokens::WINDOW);
    assert!(super::texts_under(&rt, "turn:#1").iter().any(|t| t.ends_with("note from session 0")));
    open(&mut rt, SESSION_IDS[1]);
    let texts = super::texts_under(&rt, "turn:#1");
    assert!(texts.iter().any(|t| t.ends_with("note from session 1")), "{texts:?}");
}
