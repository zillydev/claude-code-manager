//! Where a remote session meets this Mac's desktop: Zed opens its folders and files over SSH, its delete names the
//! machine whose trash takes it, an offline machine's sessions are not deleted, and a remote default project survives
//! until its machine answers.

use ccm_core::{Command, Event};
use ccm_domain::backend::TranscriptDelta;
use ccm_ui::list::ProjectPick;
use ccm_ui::state::Surface;

use super::{fleet, past_grace};
use crate::support::{click, elements};

fn zed_targets(fleet: &crate::test_app::fleet::Fleet) -> Vec<String> {
    fleet.sent_to("This Mac").into_iter().filter_map(|c| if let Command::OpenInZed { dir } = c { Some(dir) } else { None }).collect()
}

#[test]
fn a_remote_default_project_filters_the_window_and_opens_in_zed_over_ssh() {
    let mut app = fleet().settings(|c| c.ui.default_project = "dir@omarchy:~/my/Dev/beeper-clone".into()).start();
    app.settle();
    let Some(ProjectPick::Dir(folder)) = app.rt.state.filters.project.clone() else { panic!("{:?}", app.rt.state.filters.project) };
    let fleet = app.fleet.clone().unwrap();
    assert_eq!(folder.machine, fleet.id_of("omarchy"));
    assert!(folder.path.ends_with("/my/Dev/beeper-clone"), "~ is omarchy's home: {}", folder.path);
    assert_eq!(app.rt.state.visible().count(), 1);
    click(&mut app.rt, "open-in-zed");
    assert_eq!(zed_targets(&fleet), [format!("ssh://omarchy/{}", folder.path.trim_start_matches('/'))]);
}

#[test]
fn a_remote_cannot_write_into_a_local_sessions_window_or_steer_it() {
    let mut app = fleet().start();
    app.settle();
    let fleet = app.fleet.clone().unwrap();
    let id = app.sid("inbox/login");
    app.rt.update(|s, _| s.select(&id));
    app.pump_until("the local transcript", |rt| !rt.state.transcript_view().turns().is_empty());
    let turns = |app: &crate::support::TestApp| app.rt.state.transcript_view().turns().len();
    let shown = turns(&app);
    let opened = |c: Command| if let Command::OpenTranscript { view, .. } = c { Some(view) } else { None };
    let view = fleet.sent_to("This Mac").into_iter().filter_map(opened).next_back().unwrap();
    let emptied = || Event::TranscriptDelta { view, delta: TranscriptDelta::default() };
    let session = fleet.session("omarchy", 0);
    fleet.push("omarchy", emptied());
    fleet.push("omarchy", Event::TranscriptFailed { view, error: "gone".into() });
    fleet.push("omarchy", Event::OpenSession { window: Some(app.rt.state.key().to_string()), session: session.clone() });
    fleet.push("omarchy", Event::OpenSession { window: None, session: session.clone() });
    app.settle();
    assert_eq!((turns(&app), app.rt.state.active_id()), (shown, Some(&id)));

    app.rt.update(|s, _| s.select(&session));
    app.pump_until("the remote transcript", |rt| !rt.state.transcript_view().turns().is_empty());
    let view = fleet.sent_to("omarchy").into_iter().filter_map(opened).next_back().unwrap();
    fleet.push("omarchy", Event::TranscriptDelta { view, delta: TranscriptDelta::default() });
    app.pump_until("its own machine's change", |rt| rt.state.transcript_view().turns().is_empty());
}

#[test]
fn a_remote_file_link_opens_in_zed_over_ssh_at_its_line() {
    let mut app = fleet().start();
    app.settle();
    let fleet = app.fleet.clone().unwrap();
    let id = fleet.session("omarchy", 0);
    app.rt.update(|s, _| s.select(&id));
    app.pump_until("the remote transcript", |rt| !rt.state.transcript_view().turns().is_empty());
    let cwd = app.rt.state.rows().iter().find(|r| r.id == id).and_then(|r| r.cwd.clone()).unwrap();
    app.rt.update(|s, tx| s.open_link("src/store.rs:42", tx));
    assert_eq!(zed_targets(&fleet), [format!("ssh://omarchy/{}/src/store.rs:42", cwd.trim_start_matches('/'))]);
}

#[test]
fn a_remote_delete_names_its_machines_trash_and_an_offline_machines_sessions_stay() {
    let mut app = fleet().start();
    past_grace(&mut app);
    let fleet = app.fleet.clone().unwrap();
    let (here, gone) = (fleet.session("omarchy", 0), fleet.session("build-box", 0));
    app.rt.update(|s, _| {
        s.overlays.open(Surface::ConfirmDelete(vec![here.clone()]));
    });
    app.settle();
    let tree = elements(&app.rt);
    assert_eq!(tree.text("delete-trash"), Some("Its file moves to ~/.claude/.trash/claude-code-manager/ on omarchy."));
    app.rt.update(|s, _| {
        s.overlays.close_where(|l| matches!(l, Surface::ConfirmDelete(_)));
        s.overlays.open(Surface::ConfirmDelete(vec![here.clone(), gone.clone()]));
    });
    app.settle();
    let tree = elements(&app.rt);
    assert_eq!(tree.text("delete-offline"), Some("build-box is offline: its sessions stay until it reconnects."));
    click(&mut app.rt, "delete-confirm");
    let asked = |label: &str| fleet.sent_to(label).into_iter().any(|c| matches!(c, Command::Delete { .. }));
    assert!(asked("omarchy"), "the reachable one is deleted on its machine");
    assert!(!asked("build-box"), "nothing goes to an offline machine");
}

#[test]
fn a_link_to_a_remote_session_opens_it_though_this_macs_router_does_not_know_it() {
    let mut app = fleet().start();
    app.settle();
    let id = app.fleet.clone().unwrap().session("omarchy", 1);
    let url = ccm_domain::DeepLink::Session(id.clone()).to_url();
    app.rt.update(|s, tx| ccm_ui::state::open_url(s, &url, tx));
    app.pump_until("the remote session shown", |rt| rt.state.active_id() == Some(&id));
    assert_eq!(app.rt.state.link_refused(), None);
}

#[test]
fn quit_names_the_configured_remotes_whose_sessions_it_leaves_alone() {
    let mut app = super::fleet_live().start();
    app.send("inbox/dark", "Which one?");
    app.until_host("inbox/dark", ccm_domain::SessionState::AwaitingInput);
    app.rt.update(|s, tx| assert_eq!(ccm_ui::state::quit_request(s, tx), rune::QuitResponse::Defer));
    app.settle();
    let guard = app.rt.state.guard().cloned().unwrap();
    assert_eq!(guard.closing, ccm_ui::state::Closing::App(vec!["omarchy".into(), "build-box".into()]));
    assert!(elements(&app.rt).has("guard-remotes"));
}
