//! Several windows over one `Shared`: ⌘N opens a handle through `rune::open_window` (in process no event loop runs, so
//! it is never bound, has no native window and nothing panics), every window has its own state, and the backend's
//! router learns what each shows (a link for a session goes to the window opened for it). Whether Rune focuses a window
//! or reports its number is a real-window check, not one these tests make.

use std::cell::Cell;
use std::time::Duration;

use ccm_core::Command;
use ccm_domain::SessionState::Idle;
use ccm_ui::state::Tab;

use crate::support::{Replay, Seed, TestApp, click, cmd, elements, escape, frames};

#[test]
fn pump_checks_an_immediate_wake_with_a_quiet_backend() {
    let mut app = TestApp::read_only();
    let checks = Cell::new(0);
    app.rt.update(|_, tx| tx.wake_after(Duration::ZERO));
    app.pump_until("the immediate wake", |rt| {
        checks.set(checks.get() + 1);
        rt.wake_deadline().is_none()
    });
    assert_eq!(checks.get(), 2, "check the frame that arms the wake and the frame that consumes it");
}

#[test]
fn pump_observes_an_immediate_wake_before_another_windows_timer() {
    let mut app = TestApp::read_only();
    let (_, mut other) = app.second_window(None);
    app.quiet();
    let clocks = (app.rt.clock, other.clock, app.now_ms());
    app.rt.update(|_, tx| tx.wake_after(Duration::from_secs(1)));
    other.update(|_, tx| tx.wake_after(Duration::ZERO));

    app.pump_with(&mut [&mut other], "the immediate wake", |_, others| others[0].wake_deadline().is_none());
    assert_eq!((app.rt.clock, other.clock, app.now_ms()), clocks, "check the due frame before advancing to a later timer");
}

// Rune polls are function pointers, so both windows read the test thread's frame count.
thread_local! {
    static PUMP_FRAME: Cell<usize> = const { Cell::new(0) };
}

#[test]
fn pump_retries_a_wake_armed_during_another_windows_retry() {
    let mut app = TestApp::read_only();
    let (_, mut other) = app.second_window(None);
    app.quiet();
    let clocks = (app.rt.clock, other.clock, app.now_ms());
    PUMP_FRAME.set(0);
    app.rt.update(|_, tx| tx.wake_after(Duration::ZERO));
    other.poll = Some(|_, _, tx| {
        if PUMP_FRAME.get() == 1 {
            tx.wake_after(Duration::ZERO);
        }
        false
    });

    app.pump_with(&mut [&mut other], "both immediate wakes consumed", |rt, others| {
        let armed = (rt.wake_deadline().is_some(), others[0].wake_deadline().is_some());
        let frame = PUMP_FRAME.get();
        PUMP_FRAME.set(frame + 1);
        assert_eq!(armed, [(true, false), (false, true), (false, false)][frame]);
        frame == 2
    });
    assert_eq!((app.rt.clock, other.clock, app.now_ms()), clocks, "each window needs its own zero-time retry");
}

#[test]
fn pump_advances_when_windows_alternate_immediate_wakes() {
    let mut app = TestApp::read_only();
    let (_, mut other) = app.second_window(None);
    app.quiet();
    let start = (app.rt.clock, other.clock, app.now_ms());
    PUMP_FRAME.set(0);
    app.rt.poll = Some(|_, _, tx| {
        if PUMP_FRAME.get().is_multiple_of(2) {
            tx.wake_after(Duration::ZERO);
        }
        false
    });
    other.poll = Some(|_, _, tx| {
        if !PUMP_FRAME.get().is_multiple_of(2) {
            tx.wake_after(Duration::ZERO);
        }
        false
    });

    app.pump_with(&mut [&mut other], "a positive frame", |rt, others| {
        PUMP_FRAME.set(PUMP_FRAME.get() + 1);
        assert!(PUMP_FRAME.get() <= 12, "keep each window's retry until the clock advances");
        rt.clock > start.0 && others[0].clock > start.1
    });
    assert!(app.now_ms() > start.2);
}

fn wake_every_frame(_: &mut ccm_ui::WindowShell, _: f64, tx: &mut rune::Tx) -> bool {
    tx.wake_after(Duration::ZERO);
    false
}

#[test]
fn pump_reaches_a_timer_while_another_window_keeps_waking_immediately() {
    let mut app = TestApp::read_only();
    let (_, mut other) = app.second_window(None);
    app.quiet();
    let start = app.now_ms();
    app.rt.update(|_, tx| tx.wake_after(Duration::from_secs(1)));
    other.poll = Some(wake_every_frame);

    let checks = Cell::new(0);
    app.pump_with(&mut [&mut other], "the first window's timer", |rt, _| {
        checks.set(checks.get() + 1);
        assert!(checks.get() <= 12, "advance to the next visible deadline when an immediate wake keeps rearming");
        rt.wake_deadline().is_none()
    });
    assert_eq!(app.now_ms() - start, 1_000, "stop at the timer's deadline");
}

#[test]
fn pump_steps_a_frame_when_only_immediate_wakes_are_visible() {
    let mut app = TestApp::read_only();
    app.quiet();
    let start = app.rt.clock;
    app.rt.poll = Some(wake_every_frame);
    let checks = Cell::new(0);
    app.pump_until("a positive frame", |rt| {
        checks.set(checks.get() + 1);
        assert!(checks.get() <= 12, "step the clock even when a poll masks every later wake");
        rt.clock > start
    });
    assert!(app.rt.clock - start <= 1.0 / 60.0, "keep the forced step within one frame");
}

#[test]
fn cmd_n_opens_a_handle_keyed_by_the_next_nonce() {
    let mut app = TestApp::read_only();
    let rt = &mut app.rt;
    cmd(rt, 'n');
    let keys: Vec<String> = rt.state.open_window_keys().iter().map(ToString::to_string).collect();
    assert_eq!(keys, ["main#1", "window#2"]);
    let Some(second) = rt.state.open_window_keys().pop() else { panic!("two windows") };
    assert!(rt.state.shared().has_handle(&second), "the registry holds the new window's handle");
    assert_eq!(rt.state.shared().window_number(&second), None, "an unbound handle has no native number");
    cmd(rt, '4');
    assert_eq!(elements(rt).label("open-head"), Some("0 open, 2 windows"), "the Open tab counts both");
    assert_eq!(rt.state.shared().window_number(rt.state.key()), None);
}

#[test]
fn each_new_window_gets_a_fresh_nonce() {
    let mut app = TestApp::read_only();
    let mut keys = Vec::new();
    app.rt.update(|s, _| keys = (0..3).map(|_| s.open_kind(ccm_domain::window::WindowKind::Session).to_string()).collect());
    assert_eq!(keys, ["window#2", "window#3", "window#4"]);
}

#[test]
fn an_other_window_card_brings_its_window_forward() {
    let mut app = Seed::new().replay("inbox/tokens", Replay::new("claude-wire/turn-reply")).start();
    let (_, mut second) = app.second_window(None);
    let (third, mut other) = app.second_window(None);
    app.send_in(&third, "inbox/tokens", "Go on.");
    app.until_host("inbox/tokens", Idle);
    let theirs = app.id("inbox/tokens").to_owned();
    frames(&mut [&mut app.rt, &mut second, &mut other]);
    cmd(&mut app.rt, '4');
    assert_eq!(elements(&app.rt).label("open-head"), Some("1 open, 3 windows"));
    click(&mut app.rt, &format!("host:{theirs}"));
    assert_eq!(app.rt.state.shared().focus_asked().map(|k| k.to_string()).as_deref(), Some("window#3"));
}

#[test]
fn two_windows_keep_their_own_tab_selection_and_overlays() {
    let mut app = TestApp::read_only();
    let (key, mut other) = app.second_window(None);
    let dark = app.sid("inbox/dark");
    assert_eq!(key.to_string(), "window#2");
    assert_eq!(other.state.session().rows().len(), app.rt.state.session().rows().len(), "the second window reads the shared catalog");
    let main = &mut app.rt;
    cmd(main, '2');
    click(&mut other, &format!("session:{dark}"));
    cmd(main, ',');
    assert_eq!((main.state.session().sidebar.tab, other.state.session().sidebar.tab), (Tab::Bookmarks, Tab::Sessions));
    assert_eq!(main.state.session().active_id(), None);
    assert_eq!(other.state.session().active_id(), Some(&dark));
    assert!(elements(main).has("settings") && !elements(&other).has("settings"), "Settings opened in one window only");
    escape(&mut other);
    assert!(elements(main).has("settings"), "the other window's Escape leaves this window's stack alone");
    escape(main);
    assert!(!elements(main).has("settings"));
}

#[test]
fn a_window_opened_for_a_session_shows_it_and_takes_its_links() {
    let mut app = Seed::new().start();
    let tokens = app.sid("inbox/tokens");
    let (key, mut other) = app.second_window(Some(tokens.clone()));
    assert_eq!(key.to_string(), "window#2");
    assert_eq!(other.state.session().active_id(), Some(&tokens));
    assert_eq!(elements(&other).text("session-name").map(str::to_owned), Some(app.listed("inbox/tokens").title));
    app.backend.send(Command::OpenUrl { url: format!("claude-code-manager://session/{tokens}") });
    app.pump_with(&mut [&mut other], "the link at the window showing it", |rt, _| rt.state.shared().focus_asked() == Some(key.clone()));
    assert_eq!(app.rt.state.session().active_id(), None, "the first window keeps what it showed");
}

#[test]
fn a_closed_window_is_no_longer_woken_by_the_backend() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let app = TestApp::read_only();
    let (_, mut other) = app.second_window(None);
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&wakes);
    // A headless runtime hands `setup` a waker that does nothing, so the window's own setup runs again with one that counts.
    other.update(|s, _| ccm_ui::state::setup(s, Arc::new(move || _ = counted.fetch_add(1, Ordering::SeqCst))));
    // `Outbox::push` wakes in the order wakers were added, so once `marker` (added last) fires every earlier one has run.
    let marker = || {
        let (tx, rx) = std::sync::mpsc::channel();
        app.backend.add_waker(Arc::new(move || _ = tx.send(())));
        app.backend.send(Command::LoadSettings);
        rx.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|e| panic!("no backend wake: {e}"));
    };
    marker();
    assert!(wakes.load(Ordering::SeqCst) > 0, "an open window is woken by the backend");
    other.update(ccm_ui::state::on_close);
    drop(other);
    let before = wakes.load(Ordering::SeqCst);
    marker();
    assert_eq!(wakes.load(Ordering::SeqCst), before, "the closed window's waker left with its slot");
}

#[cfg(debug_assertions)]
mod mixed {
    use super::*;
    use crate::support::{busy, type_text};
    use ccm_domain::window::WindowKind;
    use ccm_ui::{
        WindowSpawn,
        state::{on_close, on_reopen, quit_request},
    };

    fn inspector() -> WindowSpawn {
        WindowSpawn::default_for(WindowKind::Inspector)
    }
    fn first() -> TestApp {
        let w = ccm_ui::RelaunchWindow { kind: WindowKind::Inspector, space: None, placement: None, state: inspector().encode() };
        Seed::new().envelopes(vec![w]).start()
    }

    #[test]
    fn inspector_callbacks_project_the_shell_across_edit_layout_press_and_scroll() {
        let mut app = first();
        let rt = &mut app.rt;
        assert!(rt.state.inspector().width > 0.);
        click(rt, "query");
        type_text(rt, "filter");
        rt.frame(0.);
        assert_eq!(rt.state.inspector().relaunch_query(), "filter");
        click(rt, "entry-2");
        assert_eq!(rt.state.inspector().selected, Some(2));
        let (x, y) = rt.find("inspector-list").unwrap();
        rt.pointer_move(x, y);
        rt.wheel(x, y, -3100.);
        crate::support::settle(rt);
        assert!(!elements(rt).has("entry-2"), "{:?}", rt.scroll_offset_f64("inspector-list"));
        rt.wheel(x, y, 5000.);
        crate::support::settle(rt);
        click(rt, "entry-3");
        assert_eq!(rt.state.inspector().selected, Some(3));
    }

    #[test]
    fn dock_broadcast_spawns_once_and_notification_survives_both_target_and_bootstrap_close() {
        let mut app = first();
        let shared = app.rt.state.shared().clone();
        let (_, mut peer) = app.sibling(inspector());
        let id = app.sid("inbox/login");
        assert!(shared.session_window_keys().is_empty());
        for rt in [&mut app.rt, &mut peer] {
            rt.update(|s, tx| assert!(!on_reopen(s, true, tx)));
            rt.update(|s, tx| {
                on_reopen(s, false, tx);
            });
        }
        assert_eq!(shared.session_window_keys().len(), 1);
        let (key, mut session) = app.second_window(None);
        session.window_focus(true);
        shared.route_notification(id.clone());
        session.frame(0.);
        assert_eq!(session.state.session().active_id(), Some(&id));
        assert_eq!(shared.focus_asked(), Some(key));
        app.rt.update(on_close);
        shared.route_notification(id.clone());
        session.update(on_close);
        peer.frame(0.);
        assert!(shared.is_oldest(peer.state.key()));
        assert_eq!(shared.session_window_keys().len(), 1);
    }

    #[test]
    fn notification_and_external_link_spawn_without_a_session_host() {
        for notification in [true, false] {
            let mut app = first();
            let id = app.sid("inbox/login");
            if notification {
                app.rt.state.shared().route_notification(id.clone());
            } else {
                app.rt.update(|s, tx| ccm_ui::state::open_url(s, &format!("ccm://session/{id}"), tx));
            }
            app.pump_until("the external request opens one session", |rt| rt.state.shared().session_window_keys().len() == 1);
            let shared = app.rt.state.shared();
            let key = &shared.session_window_keys()[0];
            assert_eq!(shared.opened_for(key), Some(id));
        }
    }

    #[test]
    fn guard_prefers_the_latest_session_then_the_surviving_inspector() {
        let mut app = busy(Seed::new(), "inbox/login");
        let (key, mut peer) = app.sibling(inspector());
        let (second, mut session) = app.second_window(None);
        session.window_focus(true);
        peer.window_focus(true);
        let shared = peer.state.shared().clone();
        assert_eq!(shared.best_quit_guard_window(), Some(second));
        peer.update(|s, tx| assert_eq!(quit_request(s, tx), rune::QuitResponse::Defer));
        frames(&mut [&mut session, &mut peer]);
        assert!(elements(&session).has("guard"));
        assert!(!elements(&peer).has("guard"));
        session.update(on_close);
        app.rt.update(on_close);
        assert_eq!(shared.best_quit_guard_window(), Some(key));
        peer.update(|s, tx| assert_eq!(quit_request(s, tx), rune::QuitResponse::Defer));
        peer.frame(0.);
        assert!(elements(&peer).has("guard"));
        click(&mut peer, "guard-cancel");
        assert!(peer.state.guard().is_none());
    }
}

#[cfg(debug_assertions)]
#[test]
fn todo_updates_and_streaming_have_independent_redraws() {
    let mut app = TestApp::read_only();
    let (_, mut inspector) = app.sibling(ccm_ui::WindowSpawn::default_for(ccm_domain::window::WindowKind::Inspector));
    app.pump_with(&mut [&mut inspector], "local todo subscription", |_, peers| peers[0].state.inspector().catalog.revision() > 0);
    app.quiet();
    let views = app.rt.state.session().view_stats.views();
    std::fs::write(app.config.path().join("todos.json"), b"{").unwrap();
    app.backend.poll_now();
    app.pump_with(&mut [&mut inspector], "external edit", |_, others| others[0].state.inspector().catalog.doc.error.is_some());
    assert_eq!(app.rt.state.session().view_stats.views(), views);
    let count = inspector.state.inspector().redraws.get();
    let id = app.sid("inbox/login");
    app.rt.update(|s, _| s.session_mut().select(&id));
    app.pump_with(&mut [&mut inspector], "session transcript", |rt, _| !rt.state.session().transcript_view().turns().is_empty());
    assert_eq!(inspector.state.inspector().redraws.get(), count);
}

#[cfg(debug_assertions)]
#[test]
fn a_third_controller_owns_its_codec_and_never_becomes_a_chat_home() {
    use ccm_domain::window::WindowKind;
    use ccm_ui::{WindowSpawn, relaunch_windows, relaunch_windows_args};
    let mut app = Seed::new().start();
    let (key, mut third) = app.sibling(WindowSpawn::default_for(WindowKind::Counter));
    click(&mut third, "count");
    third.frame(0.);
    let shared = app.rt.state.shared().clone();
    let windows = relaunch_windows(&relaunch_windows_args(&shared.relaunch_windows(&key)));
    assert_eq!(windows[0].kind, WindowKind::Counter);
    assert_eq!(windows[0].state, serde_json::json!(1));
    assert_eq!(shared.session_window_keys(), [app.rt.state.key().clone()]);
    app.rt.update(ccm_ui::state::on_close);
    let id = app.sid("inbox/tokens");
    shared.route_notification(id.clone());
    third.frame(0.);
    let host = shared.session_window_keys().pop().unwrap();
    assert_eq!(shared.opened_for(&host), Some(id));
}
