use super::*;
use crate::window::{BlockReason, WindowKeys};

fn id(raw: &str) -> SessionId {
    SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"))
}

/// The app's windows as the UI keeps them: it mints the keys and reports each window to the router.
#[derive(Default)]
struct App {
    keys: WindowKeys,
    r: Router,
}

impl App {
    fn open(&mut self, label: &str) -> WindowKey {
        let key = self.keys.open(label);
        assert_eq!(self.r.step(RouterInput::Opened { window: key.clone(), window_number: None }), vec![]);
        key
    }

    /// An open, listening window.
    fn ready(&mut self, label: &str) -> WindowKey {
        let key = self.open(label);
        self.r.step(RouterInput::Listening { window: key.clone() });
        key
    }
}

fn link(router: &mut Router, session: &SessionId, now_ms: u64) -> Vec<RouterEffect> {
    router.step(RouterInput::Link { session: session.clone(), now_ms })
}

fn show_link(window: &WindowKey, session: &SessionId) -> RouterEffect {
    RouterEffect::OpenSession { window: Some(window.clone()), session: session.clone() }
}

#[test]
fn a_link_goes_to_the_window_showing_its_session_then_the_host_owner_then_the_last_focused() {
    let mut app = App::default();
    let main = app.ready("main");
    let (w1, w2) = (app.ready("window"), app.ready("window"));
    let (a, b, c, d) = (id("a"), id("b"), id("c"), id("d"));
    let r = &mut app.r;
    r.step(RouterInput::Shows { window: w2.clone(), session: Some(a.clone()) });
    r.step(RouterInput::HostStarted { session: b.clone(), owner: w1.clone() });
    r.step(RouterInput::Focused { window: w2.clone() });
    assert_eq!(link(r, &a, 0), vec![show_link(&w2, &a)]);
    assert_eq!(link(r, &b, 0), vec![show_link(&w1, &b)]);
    assert_eq!(link(r, &c, 0), vec![show_link(&w2, &c)]);
    r.step(RouterInput::Closed { window: w2 });
    assert_eq!(link(r, &d, 0), vec![show_link(&main, &d)], "with nothing focused, main comes first");
}

#[test]
fn main_wins_a_tie_between_windows_showing_the_session() {
    let mut app = App::default();
    let w1 = app.ready("window");
    let main = app.ready("main");
    let a = id("a");
    for w in [&w1, &main] {
        app.r.step(RouterInput::Shows { window: w.clone(), session: Some(a.clone()) });
    }
    assert_eq!(link(&mut app.r, &a, 0), vec![show_link(&main, &a)]);
}

#[test]
fn a_repeat_within_two_seconds_is_dropped() {
    let mut app = App::default();
    let main = app.ready("main");
    let (a, b) = (id("a"), id("b"));
    let r = &mut app.r;
    assert_eq!(link(r, &a, 10_000), vec![show_link(&main, &a)]);
    assert_eq!(link(r, &a, 11_999), vec![]);
    assert_eq!(link(r, &b, 11_999), vec![show_link(&main, &b)], "another session is no repeat");
    assert_eq!(link(r, &a, 12_000), vec![show_link(&main, &a)]);
    assert_eq!(link(r, &a, 14_000), vec![show_link(&main, &a)], "the window counts from the last handled link");
}

#[test]
fn with_no_window_open_a_link_opens_a_new_one() {
    let mut app = App::default();
    let a = id("a");
    let new_window = RouterEffect::OpenSession { window: None, session: a.clone() };
    assert_eq!(link(&mut app.r, &a, 0), vec![new_window.clone()]);
    assert_eq!(app.r.pending_link(), None);
    let main = app.open("main");
    assert_eq!(link(&mut app.r, &a, 5_000), vec![], "main is open but not listening yet");
    assert_eq!(app.r.step(RouterInput::Closed { window: main }), vec![new_window], "its window went, so a new one opens");
    assert_eq!(app.r.pending_link(), None);
}

#[test]
fn a_link_waits_for_its_window_to_listen() {
    let mut app = App::default();
    let window = app.open("main");
    let a = id("a");
    assert_eq!(link(&mut app.r, &a, 0), vec![]);
    assert_eq!(app.r.pending_link(), Some(&a));
    assert_eq!(app.r.step(RouterInput::Opened { window: window.clone(), window_number: Some(7) }), vec![]);
    assert_eq!(app.r.step(RouterInput::Listening { window: window.clone() }), vec![show_link(&window, &a)]);
    assert_eq!(app.r.pending_link(), None);
    assert_eq!(app.r.step(RouterInput::Focused { window }), vec![], "a delivered link is delivered once");
}

#[test]
fn a_waiting_link_follows_its_session_to_a_listening_window() {
    let mut app = App::default();
    let main = app.open("main");
    let other = app.ready("window");
    let a = id("a");
    let r = &mut app.r;
    r.step(RouterInput::Shows { window: main.clone(), session: Some(a.clone()) });
    assert_eq!(link(r, &a, 0), vec![], "main shows it but is not listening yet");
    r.step(RouterInput::Shows { window: main.clone(), session: None });
    assert_eq!(r.pending_link(), Some(&a), "main is still the fallback and still not listening");
    assert_eq!(r.step(RouterInput::Shows { window: other.clone(), session: Some(a.clone()) }), vec![show_link(&other, &a)]);
}

#[test]
fn a_closed_window_releases_its_hosts_and_its_number() {
    let mut app = App::default();
    let (main, w) = (app.ready("main"), app.ready("window"));
    let (a, b) = (id("a"), id("b"));
    let r = &mut app.r;
    r.step(RouterInput::Opened { window: w.clone(), window_number: Some(42) });
    r.step(RouterInput::Opened { window: w.clone(), window_number: None });
    r.step(RouterInput::HostStarted { session: a.clone(), owner: w.clone() });
    r.step(RouterInput::HostStarted { session: b.clone(), owner: main.clone() });
    assert_eq!(r.status_window(&a), Some(42), "a repeat without a number keeps the one known");
    assert_eq!(
        r.step(RouterInput::Closed { window: w.clone() }),
        vec![RouterEffect::ReleaseHosts { window: w.clone(), sessions: vec![a.clone()] }]
    );
    assert_eq!((r.host_owner(&a), r.status_window(&a), r.window_number(&w)), (None, None, None));
    assert_eq!(r.host_owner(&b), Some(&main));
    assert_eq!(r.step(RouterInput::Opened { window: w.clone(), window_number: Some(43) }), vec![]);
    assert_eq!((r.window_number(&w), r.windows().count()), (None, 1), "a late callback never reopens a closed window");
    assert_eq!(r.step(RouterInput::Closed { window: w.clone() }), vec![]);
    let late = r.step(RouterInput::HostStarted { session: a.clone(), owner: w.clone() });
    assert_eq!(late, vec![RouterEffect::ReleaseHosts { window: w, sessions: vec![a.clone()] }], "a host whose window went is torn down");
    assert_eq!(r.host_owner(&a), None);
}

#[test]
fn a_nonce_names_one_window() {
    let mut app = App::default();
    let main = app.open("main");
    let mut other = WindowKeys::new();
    let clash = other.open("window");
    assert_eq!(clash.nonce(), main.nonce());
    app.r.step(RouterInput::Opened { window: clash.clone(), window_number: Some(1) });
    assert_eq!(app.r.windows().collect::<Vec<_>>(), vec![&main], "a second issuer's key never shadows an open window");
}

#[test]
fn cmd_w_guards_the_windows_own_hosts_and_cmd_q_every_host() {
    let mut app = App::default();
    let (main, w) = (app.ready("main"), app.ready("window"));
    let (a, b) = (id("a"), id("b"));
    let r = &mut app.r;
    r.step(RouterInput::HostStarted { session: a.clone(), owner: main.clone() });
    r.step(RouterInput::HostStarted { session: b.clone(), owner: w.clone() });
    assert_eq!(r.guard(GuardScope::App), CloseDecision::Allow, "idle hosts never block");
    r.step(RouterInput::HostRun { session: b.clone(), run: SessionState::AwaitingInput });
    let waiting = CloseDecision::Block(BlockReason { running: vec![], awaiting_input: vec![b.clone()] });
    assert_eq!(r.guard(GuardScope::Window(&main)), CloseDecision::Allow);
    assert_eq!(r.guard(GuardScope::Window(&w)), waiting);
    assert_eq!(r.guard(GuardScope::App), waiting);
    r.step(RouterInput::HostRun { session: a.clone(), run: SessionState::Running });
    let both = CloseDecision::Block(BlockReason { running: vec![a.clone()], awaiting_input: vec![b.clone()] });
    assert_eq!(r.guard(GuardScope::App), both);
    r.step(RouterInput::HostStarted { session: a.clone(), owner: w.clone() });
    assert_eq!(r.guard(GuardScope::Window(&main)), CloseDecision::Allow, "a host started elsewhere moved");
    r.step(RouterInput::HostEnded { session: b });
    assert_eq!(r.guard(GuardScope::Window(&w)), CloseDecision::Allow);
}

#[test]
fn the_quit_prompt_goes_to_the_focused_window_else_main() {
    let mut app = App::default();
    assert_eq!(app.r.quit_prompt_window(), None);
    let w = app.ready("window");
    let main = app.ready("main");
    assert_eq!(app.r.quit_prompt_window(), Some(&main));
    app.r.step(RouterInput::Focused { window: w.clone() });
    assert_eq!(app.r.quit_prompt_window(), Some(&w));
}
