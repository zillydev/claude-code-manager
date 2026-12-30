//! An installed update over a fake watcher: the sidebar's notice and Settings → About's row while ready, dismissed for
//! one build, waiting on running turns, failed with Retry, and a restart that reopens the shown session and quits past
//! the busy-session dialog.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use ccm_ui::state::quit_request;
use ccm_ui::{BuildIdentity, RelaunchSidebar, UpdateHost, UpdateState, WindowShell, relaunch_windows};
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
    spaces: BTreeMap<u32, u64>,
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

    fn set_space(&self, window_number: u32, space: u64) {
        self.with(|f| {
            f.spaces.insert(window_number, space);
        });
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
    fn window_space(&self, window_number: u32) -> Option<u64> {
        self.with(|f| f.spaces.get(&window_number).copied())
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

fn settings(rt: &mut Runtime<WindowShell>) {
    cmd(rt, ',');
    assert!(rt.state.session().settings_open());
}

/// Whether the element keyed `key` is shown and can be pressed (a disabled control takes no focus).
fn pressable(rt: &Runtime<WindowShell>, key: &str) -> Option<bool> {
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
    app.rt.update(|s, _| s.session_mut().select(&id));
    settle(&mut app.rt);
    let mut response = None;
    app.rt.update(|s, tx| response = Some(quit_request(s, tx)));
    assert_eq!(response, Some(QuitResponse::Defer), "a plain quit asks first while a turn runs");
    app.rt.update(|s, _| s.cancel_guard());
    settle(&mut app.rt);

    click(&mut app.rt, "update-restart");
    let restarts = host.restarts();
    assert_eq!(restarts.len(), 1);
    let reopened = relaunch_windows(&restarts[0]);
    assert_eq!(reopened.len(), 1);
    assert_eq!(ccm_ui::SessionSeed::decode(&reopened[0].state).unwrap().session.as_ref().map(|s| &s.id), Some(&id));
    assert_eq!(app.rt.shell_request, Some(Shell::Quit));
    assert!(app.rt.state.session().is_restarting_for_update());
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
    let restarts = host.restarts();
    assert_eq!(restarts.len(), 2);
    let reopened = relaunch_windows(&restarts[1]);
    assert_eq!(reopened.len(), 1);
    assert_eq!(ccm_ui::SessionSeed::decode(&reopened[0].state).unwrap().session, None, "no session shown, none to reopen");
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
    app.pump_until("the relaunched session shown", |rt| rt.state.session().active().is_some_and(|row| row.id == id));
}

#[test]
fn restart_captures_every_open_window_with_active_first_and_each_sidebar() {
    let host = FakeHost::new(ready("24"));
    host.set_space(101, 626);
    host.set_space(202, 482);
    host.set_space(303, 636);
    let mut app = busy(Seed::new().size(ROOMY).update(host.clone()), "inbox/login");
    let first_id = app.sid("inbox/login");
    let second_id = app.sid("inbox/tokens");
    let main_key = app.rt.state.key().clone();
    app.rt.state.shared().set_window_number_for_test(&main_key, 101);
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.select(&first_id);
        s.set_project(Some(ccm_ui::list::ProjectPick::Name("inbox".into())));
        s.set_provider(Some(ccm_domain::Provider::Claude));
    });
    settle(&mut app.rt);

    let (second_key, mut second) = app.second_window(Some(second_id.clone()));
    let (third_key, mut third) = app.second_window(None);
    app.rt.state.shared().set_window_number_for_test(&second_key, 202);
    app.rt.state.shared().set_window_number_for_test(&third_key, 303);
    settle(&mut second);
    second.update(|s, _| {
        let s = s.session_mut();
        s.set_provider(Some(ccm_domain::Provider::Agy));
        s.sort_by(ccm_ui::list::Column::Title);
    });
    settle(&mut second);
    settle(&mut third);
    third.update(|s, _| s.session_mut().toggle_sidebar());
    settle(&mut third);

    click(&mut second, "update-restart");
    let restarts = host.restarts();
    assert_eq!(restarts.len(), 1);
    let reopened = relaunch_windows(&restarts[0]);
    assert_eq!(reopened.len(), 3);
    assert_eq!(
        ccm_ui::SessionSeed::decode(&reopened[0].state).unwrap().session.as_ref().map(|s| &s.id),
        Some(&second_id),
        "restarting window comes first"
    );
    assert_eq!(ccm_ui::SessionSeed::decode(&reopened[0].state).unwrap().sidebar.map(|s| s.collapsed), Some(false));
    assert_eq!(
        ccm_ui::SessionSeed::decode(&reopened[0].state).unwrap().filters.as_ref().and_then(|f| f.provider),
        Some(ccm_domain::Provider::Agy)
    );
    assert_eq!(
        ccm_ui::SessionSeed::decode(&reopened[0].state).unwrap().filters.as_ref().map(|f| f.sort.column),
        Some(ccm_ui::list::Column::Title)
    );
    assert_eq!(reopened[0].space, Some(482));
    assert!(ccm_ui::SessionSeed::decode(&reopened[0].state).unwrap().hosted.is_empty());
    assert_eq!(
        ccm_ui::SessionSeed::decode(&reopened[1].state).unwrap().session.as_ref().map(|s| &s.id),
        Some(&first_id),
        "other windows keep oldest-first order"
    );
    assert_eq!(ccm_ui::SessionSeed::decode(&reopened[1].state).unwrap().sidebar.map(|s| s.collapsed), Some(false));
    assert_eq!(
        ccm_ui::SessionSeed::decode(&reopened[1].state).unwrap().filters.as_ref().and_then(|f| f.project.clone()),
        Some(ccm_ui::list::ProjectPick::Name("inbox".into()))
    );
    assert_eq!(
        ccm_ui::SessionSeed::decode(&reopened[1].state).unwrap().filters.as_ref().and_then(|f| f.provider),
        Some(ccm_domain::Provider::Claude)
    );
    assert_eq!(reopened[1].space, Some(626));
    assert_eq!(
        ccm_ui::SessionSeed::decode(&reopened[1].state).unwrap().hosted.iter().map(|s| &s.id).collect::<Vec<_>>(),
        vec![&first_id],
        "hosted session stays mapped to its home window"
    );
    assert_eq!(ccm_ui::SessionSeed::decode(&reopened[2].state).unwrap().session, None);
    assert_eq!(ccm_ui::SessionSeed::decode(&reopened[2].state).unwrap().sidebar.map(|s| s.collapsed), Some(true));
    assert_eq!(reopened[2].space, Some(636));
    assert_eq!(second.shell_request, Some(Shell::Quit));
}

#[test]
fn a_multi_window_relaunch_reopens_every_window_and_its_sidebar() {
    let first_sidebar = RelaunchSidebar { collapsed: true, width: 260 };
    let second_sidebar = RelaunchSidebar { collapsed: false, width: 340 };
    let mut app = Seed::new()
        .relaunch_windows(vec![(Some("inbox/login"), Some(first_sidebar)), (Some("inbox/tokens"), Some(second_sidebar)), (None, None)])
        .start();
    let first_id = app.sid("inbox/login");
    let second_id = app.sid("inbox/tokens");
    app.pump_until("the first relaunched window shows its session", |rt| rt.state.session().active().is_some_and(|row| row.id == first_id));
    assert!(app.rt.state.session().sidebar.collapsed, "first window kept its restored collapsed sidebar after Settings loaded");
    assert_eq!(app.rt.state.session().sidebar.requested(), 260);

    let keys = app.rt.state.open_window_keys();
    assert_eq!(keys.len(), 3, "every window from the restart reopened");
    assert_eq!(app.rt.state.shared().opened_for(&keys[1]), Some(second_id));
    assert_eq!(app.rt.state.shared().sidebar_of(&keys[1]), Some(second_sidebar));
    assert_eq!(app.rt.state.shared().opened_for(&keys[2]), None);
}

#[test]
fn a_multi_window_relaunch_restores_filters_without_default_project_overwriting_them() {
    let first_filters = ccm_ui::RelaunchFilters {
        project: Some(ccm_ui::list::ProjectPick::Name("inbox".into())),
        provider: Some(ccm_domain::Provider::Agy),
        sort: ccm_ui::list::Sort { column: ccm_ui::list::Column::Title, descending: false },
        ..ccm_ui::RelaunchFilters::default()
    };
    let cleared_filters = ccm_ui::RelaunchFilters::default();
    let mut app = Seed::new()
        .settings(|c| {
            c.ui.default_project = "name:other".into();
            c.ui.default_provider = Some(ccm_domain::Provider::Codex);
        })
        .relaunch_filtered(vec![(Some("inbox/login"), Some(first_filters.clone())), (None, Some(cleared_filters.clone()))])
        .start();
    let first_id = app.sid("inbox/login");
    app.pump_until("settings and sessions loaded", |rt| rt.state.session().active().is_some_and(|row| row.id == first_id));
    assert_eq!(app.rt.state.session().filters.project, first_filters.project, "restored project filter survives Settings defaultProject");
    assert_eq!(
        app.rt.state.session().filters.provider,
        first_filters.provider,
        "restored provider filter survives Settings defaultProvider"
    );
    assert_eq!(app.rt.state.session().sort, first_filters.sort);

    let keys = app.rt.state.open_window_keys();
    assert_eq!(keys.len(), 2);
    assert_eq!(app.rt.state.shared().filters_of(&keys[1]), Some(cleared_filters), "cleared sibling keeps All projects and All providers");
}

#[test]
fn relaunch_claims_hosted_sessions_only_when_daemon_supports_claim_hosts() {
    let mut capable = Seed::new()
        .unmounted()
        .remotes(vec![crate::remote::omarchy()])
        .relaunch_hosted(Some("inbox/login"), &["inbox/login", "inbox/tokens"])
        .start();
    let fleet = capable.fleet.clone().unwrap_or_else(|| panic!("no fleet"));
    fleet.local_offers(&["attach", ccm_domain::backend::wire::CLAIM_HOSTS]);
    capable.pump_until("sessions loaded and capabilities absorbed", |rt| {
        !rt.state.session().data().rows.is_empty() && rt.state.session().data().claims_hosts(&ccm_domain::MachineId::Local) == Some(true)
    });
    let expected = vec![capable.sid("inbox/login"), capable.sid("inbox/tokens")];
    let claimed = fleet.sent_to("This Mac").into_iter().find_map(|c| match c {
        ccm_core::Command::ClaimHosts { sessions, .. } => Some(sessions),
        _ => None,
    });
    assert_eq!(claimed, Some(expected), "capable daemon receives ClaimHosts for restored window");

    let mut older =
        Seed::new().unmounted().remotes(vec![crate::remote::omarchy()]).relaunch_hosted(Some("inbox/login"), &["inbox/login"]).start();
    let older_fleet = older.fleet.clone().unwrap_or_else(|| panic!("no fleet"));
    older_fleet.local_offers(&["attach", "barrier"]);
    older.pump_until("older daemon capabilities absorbed", |rt| {
        !rt.state.session().data().rows.is_empty() && rt.state.session().data().claims_hosts(&ccm_domain::MachineId::Local) == Some(false)
    });
    assert!(
        !older_fleet.sent_to("This Mac").iter().any(|c| matches!(c, ccm_core::Command::ClaimHosts { .. })),
        "older daemon without claim_hosts capability is never sent ClaimHosts"
    );
}

#[test]
fn restart_carries_cold_unread_sessions_on_their_last_home_window() {
    let host = FakeHost::new(ready("24"));
    let mut app = busy(Seed::new().size(ROOMY).copied().update(host.clone()), "inbox/login");
    let unread_id = app.sid("inbox/login");
    let read_id = app.sid("inbox/tokens");
    let main_key = app.rt.state.key().clone();

    // Move focus to another session, finish and close login's host (cold), then land an unread reply on login.
    app.rt.update(|s, _| s.session_mut().select(&read_id));
    settle(&mut app.rt);
    app.release("end");
    app.until_host("inbox/login", ccm_domain::SessionState::Idle);
    app.backend.send(ccm_core::Command::Chat {
        session: unread_id.clone(),
        window: main_key.to_string(),
        command: ccm_domain::backend::ChatCommand::Close { force: true },
    });
    app.pump_until("login host exited", |rt| !rt.state.session().data().activity.iter().any(|a| a.session == unread_id));
    app.advance_clock(60_000);
    app.land_turn("inbox/login");
    settle(&mut app.rt);

    click(&mut app.rt, "update-restart");
    let restarts = host.restarts();
    assert_eq!(restarts.len(), 1);
    let reopened = relaunch_windows(&restarts[0]);
    assert_eq!(
        ccm_ui::SessionSeed::decode(&reopened[0].state).unwrap().hosted.iter().map(|s| &s.id).collect::<Vec<_>>(),
        vec![&unread_id],
        "cold unread session is preserved for its Space while cold read sessions are omitted"
    );
}

#[test]
fn a_second_restart_still_carries_cold_unread_sessions_restored_by_the_first_restart() {
    let host = FakeHost::new(ready("25"));
    let mut app = Seed::new()
        .size(ROOMY)
        .copied()
        .update(host.clone())
        .relaunch_hosted(Some("inbox/tokens"), &["inbox/login", "inbox/notes"])
        .start();
    let unread_id = app.sid("inbox/login");
    let tokens_id = app.sid("inbox/tokens");
    app.pump_until("restored session shown", |rt| rt.state.session().active().is_some_and(|row| row.id == tokens_id));
    // inbox/login is cold (no Event::Activity ever names it) and unread; inbox/notes is read.
    app.advance_clock(60_000);
    app.land_turn("inbox/login");
    settle(&mut app.rt);

    click(&mut app.rt, "update-restart");
    let restarts = host.restarts();
    assert_eq!(restarts.len(), 1);
    let reopened = relaunch_windows(&restarts[0]);
    assert_eq!(
        ccm_ui::SessionSeed::decode(&reopened[0].state).unwrap().hosted.iter().map(|s| &s.id).collect::<Vec<_>>(),
        vec![&unread_id],
        "cold unread home seeded by restart #1 survives restart #2"
    );
}

#[test]
fn closing_a_window_migrates_its_cold_unread_home_to_a_surviving_window_for_restart() {
    let host = FakeHost::new(ready("25"));
    let mut app = busy(Seed::new().size(ROOMY).copied().update(host.clone()), "inbox/login");
    let unread_id = app.sid("inbox/login");
    let tokens_id = app.sid("inbox/tokens");
    let main_key = app.rt.state.key().clone();
    let (_second_key, mut second) = app.second_window(Some(tokens_id.clone()));
    settle(&mut second);

    // Finish and close login's host on main (cold), land an unread reply on it, then close main.
    app.rt.update(|s, _| s.session_mut().select(&tokens_id));
    settle(&mut app.rt);
    app.release("end");
    app.until_host("inbox/login", ccm_domain::SessionState::Idle);
    app.backend.send(ccm_core::Command::Chat {
        session: unread_id.clone(),
        window: main_key.to_string(),
        command: ccm_domain::backend::ChatCommand::Close { force: true },
    });
    app.pump_until("login host exited", |rt| !rt.state.session().data().activity.iter().any(|a| a.session == unread_id));
    app.advance_clock(60_000);
    app.land_turn("inbox/login");
    settle(&mut app.rt);
    app.rt.update(ccm_ui::state::on_close);
    settle(&mut second);

    click(&mut second, "update-restart");
    let restarts = host.restarts();
    assert_eq!(restarts.len(), 1);
    let reopened = relaunch_windows(&restarts[0]);
    assert_eq!(reopened.len(), 1);
    assert_eq!(
        ccm_ui::SessionSeed::decode(&reopened[0].state).unwrap().hosted.iter().map(|s| &s.id).collect::<Vec<_>>(),
        vec![&unread_id],
        "surviving window inherits the closed window's cold unread home"
    );
}

#[test]
fn a_restored_sibling_windows_launch_focus_does_not_mark_its_open_unread_session_read() {
    use ccm_core::Backend;
    let mut app = Seed::new().size(ROOMY).copied().start();
    let unread_id = app.sid("inbox/notes");
    let main_key = app.rt.state.key().clone();
    // Advance the clock and land an unread reply on inbox/notes while main shows another session.
    app.advance_clock(60_000);
    app.land_turn("inbox/notes");
    settle(&mut app.rt);
    assert!(app.rt.state.session().data().unread(app.rt.state.session().data().row(&unread_id).unwrap_or_else(|| panic!("row"))));

    // Open a restored sibling showing the unread session with RestoringFocus active (as open_window_restored does).
    let last = app.listed("inbox/notes").last_event_ms;
    let backend = std::sync::Arc::clone(&app.backend);
    let read_in_daemon = || backend.viewed().get(&unread_id).copied() >= last;
    let (sib_key, mut sibling) = app.second_window(Some(unread_id.clone()));
    app.rt.state.shared().begin_restoring_focus(&sib_key);
    settle(&mut sibling);

    // Synthetic macOS launch focus during placement and settling must not mark inbox/notes read in UI or backend.
    sibling.update(|s, tx| ccm_ui::state::on_focus(s, true, tx));
    settle(&mut sibling);
    settle(&mut app.rt);
    app.backend.poll_now();
    assert!(
        app.rt.state.session().data().unread(app.rt.state.session().data().row(&unread_id).unwrap_or_else(|| panic!("row"))),
        "launch focus during Space placement must leave the sibling's open session unread"
    );
    assert!(!read_in_daemon(), "daemon viewed.json must not reach the unread reply on launch focus");

    // Placement completes and refocuses main; a queued focus before blur is still suppressed.
    app.rt.state.shared().finish_relaunch_placement(&main_key);
    sibling.update(|s, tx| ccm_ui::state::on_focus(s, true, tx));
    settle(&mut sibling);
    app.backend.poll_now();
    assert!(
        app.rt.state.session().data().unread(app.rt.state.session().data().row(&unread_id).unwrap_or_else(|| panic!("row"))),
        "queued launch focus before blur must still leave the sibling's open session unread"
    );
    assert!(!read_in_daemon(), "daemon viewed.json must not reach the unread reply while settling");

    // Sibling blurs as main takes focus; later, when the user actually focuses the sibling's Space, it reads it.
    sibling.update(|s, tx| ccm_ui::state::on_focus(s, false, tx));
    app.rt.update(|s, tx| ccm_ui::state::on_focus(s, true, tx));
    sibling.update(|s, tx| ccm_ui::state::on_focus(s, true, tx));
    settle(&mut sibling);
    settle(&mut app.rt);
    app.backend.poll_now();
    assert!(
        !app.rt.state.session().data().unread(app.rt.state.session().data().row(&unread_id).unwrap_or_else(|| panic!("row"))),
        "real user focus on the sibling window marks its open session read"
    );
    // The backend's worker writes it once it takes the focus from its queue.
    let advanced = ccm_core::timing::poll_until(crate::test_app::NEVER, read_in_daemon);
    assert!(advanced, "real user focus advances daemon viewed.json");
}
