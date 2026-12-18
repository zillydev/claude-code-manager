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
fn a_link_goes_to_the_window_showing_its_session_then_the_host_home_then_the_last_focused() {
    let mut app = App::default();
    let main = app.ready("main");
    let (w1, w2) = (app.ready("window"), app.ready("window"));
    let (a, b, c, d) = (id("a"), id("b"), id("c"), id("d"));
    let r = &mut app.r;
    r.step(RouterInput::Shows { window: w2.clone(), session: Some(a.clone()) });
    r.step(RouterInput::HostStarted { session: b.clone(), window: w1.clone() });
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
fn a_send_or_answer_moves_a_hosts_home_and_showing_it_never_does() {
    let mut app = App::default();
    let (main, w) = (app.ready("main"), app.ready("window"));
    let (a, b) = (id("a"), id("b"));
    let r = &mut app.r;
    r.step(RouterInput::Opened { window: main.clone(), window_number: Some(1) });
    r.step(RouterInput::Opened { window: w.clone(), window_number: Some(2) });
    r.step(RouterInput::HostStarted { session: a.clone(), window: main.clone() });
    assert_eq!((r.home_window(&a), r.status_window(&a)), (Some(&main), Some(1)), "the first send's window is home");
    r.step(RouterInput::Shows { window: w.clone(), session: Some(a.clone()) });
    r.step(RouterInput::Focused { window: w.clone() });
    assert_eq!(r.status_window(&a), Some(1), "peeking from another window keeps the badge on its Space");
    r.step(RouterInput::HostTouched { session: a.clone(), window: w.clone() });
    assert_eq!((r.home_window(&a), r.status_window(&a)), (Some(&w), Some(2)), "a send or answer from it moves home");
    r.step(RouterInput::HostTouched { session: b.clone(), window: w.clone() });
    assert_eq!(r.home_window(&b), None, "a touch never starts a host");
    let gone = app.keys.open("window");
    r.step(RouterInput::HostTouched { session: a.clone(), window: gone });
    assert_eq!(r.home_window(&a), Some(&w), "a window the router never saw open is never home");
}

#[test]
fn a_closed_window_rehomes_its_hosts_to_the_last_focused_else_main_and_drops_its_number() {
    let mut app = App::default();
    let (main, w1, w2) = (app.ready("main"), app.ready("window"), app.ready("window"));
    let (a, b) = (id("a"), id("b"));
    let r = &mut app.r;
    r.step(RouterInput::Opened { window: w1.clone(), window_number: Some(42) });
    r.step(RouterInput::Opened { window: w1.clone(), window_number: None });
    r.step(RouterInput::Opened { window: w2.clone(), window_number: Some(7) });
    r.step(RouterInput::HostStarted { session: a.clone(), window: w1.clone() });
    r.step(RouterInput::HostStarted { session: b.clone(), window: main.clone() });
    r.step(RouterInput::HostRun { session: a.clone(), run: SessionState::Running });
    assert_eq!(r.status_window(&a), Some(42), "a repeat without a number keeps the one known");
    r.step(RouterInput::Focused { window: w2.clone() });
    assert_eq!(r.guard(GuardScope::Window(&w1)), CloseDecision::Allow, "another window stays open to hold the host");
    assert_eq!(r.step(RouterInput::Closed { window: w1.clone() }), vec![], "no host ends while a window remains");
    assert_eq!((r.home_window(&a), r.status_window(&a), r.window_number(&w1)), (Some(&w2), Some(7), None));
    assert_eq!(r.home_window(&b), Some(&main), "a host homed elsewhere stays");
    r.step(RouterInput::Closed { window: w2.clone() });
    assert_eq!(r.home_window(&a), Some(&main), "with nothing focused, main takes it");
    assert_eq!(r.step(RouterInput::Opened { window: w1.clone(), window_number: Some(43) }), vec![]);
    assert_eq!((r.window_number(&w1), r.windows().count()), (None, 1), "a late callback never reopens a closed window");
    assert_eq!(r.step(RouterInput::Closed { window: w1.clone() }), vec![]);
    let c = id("c");
    r.step(RouterInput::HostStarted { session: c.clone(), window: w1.clone() });
    assert_eq!(r.home_window(&c), Some(&main), "a host whose window went first lives in the one that remains");
}

#[test]
fn a_closed_window_drives_its_hosts_from_the_window_that_stays_and_a_window_never_opened_drives_none() {
    let mut app = App::default();
    let (main, w) = (app.ready("main"), app.ready("window"));
    let never = app.keys.open("window");
    let r = &mut app.r;
    assert_eq!((r.home_for(&main), r.home_for(&w), r.home_for(&never)), (Some(&main), Some(&w), None));
    r.step(RouterInput::Closed { window: w.clone() });
    assert_eq!(r.home_for(&w), Some(&main), "a send queued before its window's close lands in the one that stays");
    r.step(RouterInput::Closed { window: main.clone() });
    assert_eq!((r.home_for(&w), r.home_for(&main)), (None, None), "no window left");
}

#[test]
fn the_last_window_closing_releases_every_host_and_a_late_start_after_it() {
    let mut app = App::default();
    let (main, w) = (app.ready("main"), app.ready("window"));
    let (a, b) = (id("a"), id("b"));
    let r = &mut app.r;
    r.step(RouterInput::HostStarted { session: a.clone(), window: w.clone() });
    r.step(RouterInput::HostStarted { session: b.clone(), window: main.clone() });
    r.step(RouterInput::Closed { window: w.clone() });
    assert_eq!(
        r.step(RouterInput::Closed { window: main.clone() }),
        vec![RouterEffect::ReleaseHosts { window: main.clone(), sessions: vec![a.clone(), b.clone()] }]
    );
    assert_eq!((r.home_window(&a), r.home_window(&b), r.status_window(&a)), (None, None, None));
    let late = r.step(RouterInput::HostStarted { session: a.clone(), window: main.clone() });
    assert_eq!(late, vec![RouterEffect::ReleaseHosts { window: main, sessions: vec![a.clone()] }], "no window left to guard it");
    assert_eq!(r.home_window(&a), None);

    let reborn = app.ready("main");
    let r = &mut app.r;
    r.step(RouterInput::Opened { window: reborn.clone(), window_number: Some(99) });
    assert_eq!(r.step(RouterInput::HostClaimed { session: a.clone(), window: reborn.clone(), run: SessionState::Running }), vec![]);
    assert_eq!((r.home_window(&a), r.status_window(&a)), (Some(&reborn), Some(99)));
    assert_eq!(r.guard(GuardScope::App), CloseDecision::Block(BlockReason { running: vec![a], awaiting_input: vec![] }));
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
fn cmd_w_guards_only_the_last_window_and_cmd_q_every_host() {
    let mut app = App::default();
    let (main, w) = (app.ready("main"), app.ready("window"));
    let (a, b) = (id("a"), id("b"));
    let r = &mut app.r;
    r.step(RouterInput::HostStarted { session: a.clone(), window: main.clone() });
    r.step(RouterInput::HostStarted { session: b.clone(), window: w.clone() });
    assert_eq!(r.guard(GuardScope::App), CloseDecision::Allow, "idle hosts never block");
    r.step(RouterInput::HostRun { session: b.clone(), run: SessionState::AwaitingInput });
    let waiting = CloseDecision::Block(BlockReason { running: vec![], awaiting_input: vec![b.clone()] });
    assert_eq!(r.guard(GuardScope::Window(&main)), CloseDecision::Allow);
    assert_eq!(r.guard(GuardScope::Window(&w)), CloseDecision::Allow, "its host lives on in main");
    assert_eq!(r.guard(GuardScope::App), waiting);
    r.step(RouterInput::HostRun { session: a.clone(), run: SessionState::Running });
    let both = CloseDecision::Block(BlockReason { running: vec![a.clone()], awaiting_input: vec![b.clone()] });
    assert_eq!(r.guard(GuardScope::App), both);
    r.step(RouterInput::Closed { window: w.clone() });
    assert_eq!(r.guard(GuardScope::Window(&main)), both, "the last window ends every host, wherever it was home");
    r.step(RouterInput::HostEnded { session: b });
    r.step(RouterInput::HostRun { session: a.clone(), run: SessionState::Idle });
    assert_eq!(r.guard(GuardScope::Window(&main)), CloseDecision::Allow);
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

#[test]
fn ended_hosts_keep_their_status_window_and_unhosted_sessions_use_a_showing_window() {
    let mut app = App::default();
    let cli = app.ready("ccm-session");
    let main = app.ready("1:main#1");
    let other = app.ready("1:window#2");
    let (a, b, c) = (id("a"), id("b"), id("c"));
    let r = &mut app.r;
    r.step(RouterInput::Opened { window: main.clone(), window_number: Some(10) });
    r.step(RouterInput::Opened { window: other.clone(), window_number: Some(20) });

    r.step(RouterInput::HostStarted { session: a.clone(), window: other.clone() });
    r.step(RouterInput::HostEnded { session: a.clone() });
    assert_eq!(r.home_window(&a), None);
    assert_eq!(r.status_window(&a), Some(20), "ended host keeps its home window for unread badges");
    r.step(RouterInput::Shows { window: main.clone(), session: Some(a.clone()) });
    assert_eq!(r.status_window(&a), Some(20), "peeking in another window keeps the remembered home");

    // Closing the focused desktop window moves homes to another numbered window, not the unnumbered CLI pseudo-window.
    r.step(RouterInput::Focused { window: other.clone() });
    r.step(RouterInput::Closed { window: other });
    assert_eq!(r.status_window(&a), Some(10), "survivor prefers a numbered desktop window over ccm-session#1");

    r.step(RouterInput::Shows { window: main.clone(), session: Some(b.clone()) });
    assert_eq!(r.status_window(&b), Some(10));
    r.step(RouterInput::RememberHome { session: c.clone(), window: main.clone() });
    assert_eq!((r.home_window(&c), r.status_window(&c)), (None, Some(10)));
    assert_eq!(r.status_windows(), BTreeMap::from([(a, 10), (b, 10), (c, 10)]));

    r.step(RouterInput::Closed { window: main });
    assert_eq!(r.status_windows(), BTreeMap::new());
    let _ = cli;
}
