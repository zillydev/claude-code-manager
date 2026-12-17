//! An installed update over a fake watcher: the sidebar's notice and Settings → About's row while ready, dismissed for
//! one build, waiting on running turns, failed with Retry, and a restart that reopens the shown session and quits past
//! the busy-session dialog.

use std::sync::{Arc, Mutex, PoisonError};

use ccm_ui::state::quit_request;
use ccm_ui::{BuildIdentity, RELAUNCH_SESSION, State, UpdateHost, UpdateState};
use rune::{QuitResponse, Runtime, Shell};

use crate::support::{Seed, TestApp, busy, click, cmd, elements, escape, settle};

/// A watcher whose answers the test sets, recording each restart's arguments and the order of its calls.
#[derive(Default)]
pub struct FakeHost(Mutex<Fake>);

#[derive(Default)]
struct Fake {
    state: UpdateState,
    refusal: Option<String>,
    restarts: Vec<Vec<String>>,
    failures_dismissed: usize,
    calls: Vec<&'static str>,
}

impl FakeHost {
    pub fn new(state: UpdateState) -> Arc<FakeHost> {
        Arc::new(FakeHost(Mutex::new(Fake { state, ..Fake::default() })))
    }

    fn with<R>(&self, f: impl FnOnce(&mut Fake) -> R) -> R {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn set(&self, state: UpdateState) {
        self.with(|f| f.state = state);
    }

    fn refuse(&self, reason: Option<&str>) {
        self.with(|f| f.refusal = reason.map(str::to_owned));
    }

    fn restarts(&self) -> Vec<Vec<String>> {
        self.with(|f| f.restarts.clone())
    }

    fn calls(&self) -> Vec<&'static str> {
        self.with(|f| f.calls.clone())
    }
}

impl UpdateHost for FakeHost {
    fn running(&self) -> Option<BuildIdentity> {
        Some(build("23"))
    }
    fn poll(&self) -> UpdateState {
        self.with(|f| f.state.clone())
    }
    fn force_poll(&self) -> UpdateState {
        self.poll()
    }
    fn dismiss_failure(&self) {
        self.with(|f| {
            f.calls.push("dismiss_failure");
            f.failures_dismissed += 1;
            if let UpdateState::Failed { target, .. } = &f.state {
                f.state = UpdateState::Ready { target: target.clone(), blocked_reason: None };
            }
        });
    }
    fn begin_restart(&self, args: &[String]) -> Result<(), String> {
        self.with(|f| {
            f.calls.push("begin_restart");
            f.restarts.push(args.to_vec());
            match f.refusal.clone() {
                Some(reason) => Err(reason),
                None => {
                    f.state = UpdateState::Restarting;
                    Ok(())
                }
            }
        })
    }
}

pub fn build(build: &str) -> BuildIdentity {
    BuildIdentity { version: "0.9.0".into(), build: build.into(), commit: format!("c0ffee{build}") }
}

pub fn ready(at: &str) -> UpdateState {
    UpdateState::Ready { target: build(at), blocked_reason: None }
}

pub const WAITING: &str = "1 session is mid-turn. Restart once it finishes.";
pub const REFUSED: &str = "Cannot start the update: Permission denied (os error 13)";

pub fn blocked(at: &str) -> UpdateState {
    UpdateState::Ready { target: build(at), blocked_reason: Some(WAITING.into()) }
}

pub fn failed(at: &str) -> UpdateState {
    UpdateState::Failed { target: build(at), reason: REFUSED.into() }
}

const ROOMY: (f32, f32) = (1280.0, 1800.0);

fn started(host: &Arc<FakeHost>) -> TestApp {
    let mut app = Seed::new().size(ROOMY).update(host.clone()).start();
    settle(&mut app.rt);
    app
}

fn settings(rt: &mut Runtime<State>) {
    cmd(rt, ',');
    assert!(rt.state.settings_open());
}

/// Whether the element keyed `key` is shown and can be pressed (a disabled control takes no focus).
fn pressable(rt: &Runtime<State>, key: &str) -> Option<bool> {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting).map(|e| e.focusable)
}

#[test]
fn a_current_build_shows_no_notice_and_about_names_the_running_build() {
    let host = FakeHost::new(UpdateState::Current);
    let mut app = started(&host);
    assert!(!elements(&app.rt).has("update-notice"));
    settings(&mut app.rt);
    let tree = elements(&app.rt);
    assert_eq!(tree.text("about-build"), Some("23 (c0ffee23)"));
    assert!(!tree.has("about-update") && !tree.has("about-restart"));
}

#[test]
fn a_ready_build_offers_restart_in_the_sidebar_and_in_about() {
    let host = FakeHost::new(ready("24"));
    let mut app = started(&host);
    let tree = elements(&app.rt);
    assert_eq!(tree.text("update-title"), Some("Update ready"));
    assert_eq!(pressable(&app.rt, "update-restart"), Some(true));
    settings(&mut app.rt);
    let tree = elements(&app.rt);
    assert_eq!(tree.text("about-update"), Some("0.9.0 · build 24 (c0ffee24)"));
    assert_eq!(pressable(&app.rt, "about-restart"), Some(true));
}

#[test]
fn dismissing_hides_the_notice_for_that_build_until_a_newer_one_lands() {
    let host = FakeHost::new(ready("24"));
    let mut app = started(&host);
    click(&mut app.rt, "update-dismiss");
    assert!(!elements(&app.rt).has("update-notice"), "dismissed for build 24");
    settings(&mut app.rt);
    assert_eq!(pressable(&app.rt, "about-restart"), Some(true), "About still offers the dismissed build");
    escape(&mut app.rt);
    host.set(ready("25"));
    settle(&mut app.rt);
    assert!(elements(&app.rt).has("update-restart"), "a newer build shows again");
    settings(&mut app.rt);
    assert_eq!(elements(&app.rt).text("about-update"), Some("0.9.0 · build 25 (c0ffee25)"));
}

#[test]
fn a_blocked_update_explains_why_and_unblocks_on_the_next_poll() {
    let host = FakeHost::new(blocked("24"));
    let mut app = started(&host);
    let tree = elements(&app.rt);
    assert_eq!(tree.text("update-reason"), Some(WAITING));
    assert!(!tree.has("update-restart"));
    settings(&mut app.rt);
    assert_eq!(pressable(&app.rt, "about-restart"), Some(false));
    assert_eq!(elements(&app.rt).text("about-update-blocked"), Some(WAITING));
    host.set(ready("24"));
    settle(&mut app.rt);
    assert_eq!(pressable(&app.rt, "about-restart"), Some(true));
    escape(&mut app.rt);
    assert_eq!(pressable(&app.rt, "update-restart"), Some(true));
}

#[test]
fn restart_reopens_the_shown_session_and_quits_past_the_busy_dialog() {
    let host = FakeHost::new(ready("24"));
    let mut app = busy(Seed::new().update(host.clone()), "inbox/login");
    let id = app.sid("inbox/login");
    app.rt.update(|s, _| s.select(&id));
    settle(&mut app.rt);
    let mut response = None;
    app.rt.update(|s, tx| response = Some(quit_request(s, tx)));
    assert_eq!(response, Some(QuitResponse::Defer), "a plain quit asks first while a turn runs");
    app.rt.update(|s, _| s.cancel_guard());
    settle(&mut app.rt);

    click(&mut app.rt, "update-restart");
    assert_eq!(host.restarts(), [vec![RELAUNCH_SESSION.to_owned(), id.to_string()]]);
    assert_eq!(app.rt.shell_request, Some(Shell::Quit));
    assert!(app.rt.state.is_restarting_for_update());
    app.rt.update(|s, tx| response = Some(quit_request(s, tx)));
    assert_eq!(response, Some(QuitResponse::Quit), "the daemon keeps the running turn, so nothing asks");
    settle(&mut app.rt);
    let tree = elements(&app.rt);
    assert!(!tree.has("guard"));
    assert_eq!(tree.text("update-title"), Some("Restarting…"));
}

#[test]
fn a_refused_restart_shows_why_and_retry_starts_it() {
    let host = FakeHost::new(ready("24"));
    host.refuse(Some(REFUSED));
    let mut app = started(&host);
    click(&mut app.rt, "update-restart");
    settle(&mut app.rt);
    let tree = elements(&app.rt);
    assert_eq!(tree.text("update-title"), Some("Update failed"));
    assert_eq!(tree.text("update-reason"), Some(REFUSED), "the host still answers Ready; the failure stays");
    assert_eq!(app.rt.shell_request, None);
    host.refuse(None);
    click(&mut app.rt, "update-retry");
    assert_eq!(host.restarts().len(), 2);
    assert_eq!(host.restarts()[1], Vec::<String>::new(), "no session shown, none to reopen");
    assert_eq!(app.rt.shell_request, Some(Shell::Quit));
}

#[test]
fn dismissing_a_failure_clears_its_receipt_and_hides_the_notice() {
    let host = FakeHost::new(failed("24"));
    let mut app = started(&host);
    assert_eq!(elements(&app.rt).text("update-reason"), Some(REFUSED));
    click(&mut app.rt, "update-dismiss");
    settle(&mut app.rt);
    assert_eq!(host.with(|f| f.failures_dismissed), 1);
    assert!(!elements(&app.rt).has("update-notice"));
    settings(&mut app.rt);
    assert_eq!(pressable(&app.rt, "about-restart"), Some(true), "About still offers the build");
}

/// A failed handoff's receipt is what tells a host running the installed build that a retry has somewhere to go, so
/// Retry starts the restart with the receipt still there.
#[test]
fn retry_after_a_failed_handoff_restarts_without_clearing_the_receipt_first() {
    let host = FakeHost::new(failed("24"));
    let mut app = started(&host);
    click(&mut app.rt, "update-retry");
    assert_eq!(host.calls(), ["begin_restart"]);
    assert_eq!(app.rt.shell_request, Some(Shell::Quit));
}

#[test]
fn a_restart_from_about_that_fails_shows_why_there_and_in_the_dismissed_sidebar() {
    let host = FakeHost::new(ready("24"));
    host.refuse(Some(REFUSED));
    let mut app = started(&host);
    click(&mut app.rt, "update-dismiss");
    assert!(!elements(&app.rt).has("update-notice"));
    settings(&mut app.rt);
    click(&mut app.rt, "about-restart");
    settle(&mut app.rt);
    assert_eq!(app.rt.shell_request, None);
    assert_eq!(elements(&app.rt).text("about-update-failed"), Some(REFUSED));
    assert_eq!(pressable(&app.rt, "about-restart"), Some(true), "About can try again");
    escape(&mut app.rt);
    let tree = elements(&app.rt);
    assert_eq!(tree.text("update-title"), Some("Update failed"), "a new failure outranks the dismissed ready notice");
    assert_eq!(tree.text("update-reason"), Some(REFUSED));
}

#[test]
fn a_relaunch_opens_the_session_the_restart_left() {
    let mut app = Seed::new().relaunch("inbox/login").start();
    let id = app.sid("inbox/login");
    app.pump_until("the relaunched session shown", |rt| rt.state.active().is_some_and(|row| row.id == id));
}
