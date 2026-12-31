//! Where a remote session meets this Mac's desktop: Zed opens its folders and files over SSH, its delete names the
//! machine whose trash takes it, an offline machine's sessions are not deleted, and a remote default project survives
//! until its machine answers.

use ccm_core::{Command, Event};
use ccm_domain::backend::TranscriptDelta;
use ccm_domain::backend::projects::{ProjectActionOutcome, ProjectsCommand, WorkspacePrep};
use ccm_domain::{MachineId, SessionId};
use ccm_ui::list::ProjectPick;

use super::{fleet, omarchy, past_grace};
use crate::projects::{in_personal, made, new_under, playing, send_first, went};
use crate::registry::{registry_seed, start};
use crate::support::{click, elements};

pub fn zed_targets(fleet: &crate::test_app::fleet::Fleet) -> Vec<String> {
    fleet.sent_to("This Mac").into_iter().filter_map(|c| if let Command::OpenInZed { dir } = c { Some(dir) } else { None }).collect()
}

#[test]
fn a_remote_default_project_filters_the_window_and_its_session_opens_in_zed_over_ssh() {
    let mut app = fleet().settings(|c| c.ui.default_project = "dir@omarchy:~/my/Dev/beeper-clone".into()).start();
    app.settle();
    let Some(ProjectPick::Dir(folder)) = app.rt.state.session().filters.project.clone() else {
        panic!("{:?}", app.rt.state.session().filters.project)
    };
    let fleet = app.fleet.clone().unwrap();
    assert_eq!(folder.machine, fleet.id_of("omarchy"));
    assert!(folder.path.ends_with("/my/Dev/beeper-clone"), "~ is omarchy's home: {}", folder.path);
    assert_eq!(app.rt.state.session().visible().count(), 1);
    let id = app.rt.state.session().visible().next().unwrap().id.clone();
    app.rt.update(|s, _| s.session_mut().select(&id));
    app.settle();
    let tree = elements(&app.rt);
    assert!(tree.has("open-in-zed") && !tree.has("header-zed-menu"), "a remote's worktrees are not known here");
    assert_eq!(tree.label("open-in-zed"), Some("Open ~/my/Dev/beeper-clone · omarchy in Zed"));
    click(&mut app.rt, "open-in-zed");
    assert_eq!(zed_targets(&fleet), [format!("ssh://omarchy/{}", folder.path.trim_start_matches('/'))]);
}

#[test]
fn a_remote_cannot_write_into_a_local_sessions_window_or_steer_it() {
    let mut app = fleet().start();
    app.settle();
    let fleet = app.fleet.clone().unwrap();
    let id = app.sid("inbox/login");
    app.rt.update(|s, _| s.session_mut().select(&id));
    app.pump_until("the local transcript", |rt| !rt.state.session().transcript_view().turns().is_empty());
    let turns = |app: &crate::support::TestApp| app.rt.state.session().transcript_view().turns().len();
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
    assert_eq!((turns(&app), app.rt.state.session().active_id()), (shown, Some(&id)));

    app.rt.update(|s, _| s.session_mut().select(&session));
    app.pump_until("the remote transcript", |rt| !rt.state.session().transcript_view().turns().is_empty());
    let view = fleet.sent_to("omarchy").into_iter().filter_map(opened).next_back().unwrap();
    fleet.push("omarchy", Event::TranscriptDelta { view, delta: TranscriptDelta::default() });
    app.pump_until("its own machine's change", |rt| rt.state.session().transcript_view().turns().is_empty());
}

#[test]
fn a_remote_cannot_answer_for_this_macs_registry_or_make_the_session_asked_of_it() {
    let mut app = start(playing(registry_seed()).remotes(vec![omarchy()]));
    let fleet = app.fleet.clone().unwrap();
    new_under(&mut app, in_personal());
    // Asks count up from 1 across machines, so a remote can answer the ones to come.
    let forged = 1..=60;
    for ask in forged.clone() {
        let workspace = WorkspacePrep { id: "forged".into(), path: "/forged".into() };
        fleet.push("omarchy", Event::ProjectAction { ask, outcome: ProjectActionOutcome::Prepared { workspace } });
    }
    app.settle();
    send_first(&mut app, "Look into it");
    let new_session = |c| if let Command::NewSession { cwd, ask } = c { Some((cwd, ask)) } else { None };
    let new_sessions = || fleet.sent_to("This Mac").into_iter().filter_map(new_session).collect::<Vec<_>>();
    app.pump_until("the session asked for", |_| !new_sessions().is_empty());
    let act = |c| if let Command::Projects(ProjectsCommand::Act { ask, .. }) = c { Some(ask) } else { None };
    let asked = fleet.sent_to("This Mac").into_iter().filter_map(act).next_back().unwrap();
    assert!(forged.contains(&asked), "the workspace's ask {asked} was answered by omarchy first");
    let workspace = made(&app).remove(0).display().to_string();
    let (cwd, ask) = new_sessions().remove(0);
    assert_eq!(cwd, workspace, "it starts where this Mac's registry says");

    let theirs = SessionId::new("0f0f0f0f-0000-4000-8000-000000000000").unwrap();
    fleet.push("omarchy", Event::SessionCreated { session: theirs.clone(), cwd: "/forged".into(), branch: None, ask });
    app.pump_until("the prompt", |rt| went(rt, "Look into it"));
    let data = app.rt.state.session().data();
    let id = app.rt.state.session().active_id().unwrap();
    assert!(!data.created.contains_key(&theirs), "omarchy's session answers no ask of this Mac's");
    assert_eq!(data.created.get(id).map(|c| (&c.machine, &c.cwd)), Some((&MachineId::Local, &workspace)));
    assert_eq!(new_sessions().len(), 1);
}

#[test]
fn a_remote_file_link_opens_in_zed_over_ssh_at_its_line() {
    let mut app = fleet().start();
    app.settle();
    let fleet = app.fleet.clone().unwrap();
    let id = fleet.session("omarchy", 0);
    app.rt.update(|s, _| s.session_mut().select(&id));
    app.pump_until("the remote transcript", |rt| !rt.state.session().transcript_view().turns().is_empty());
    let cwd = app.rt.state.session().rows().iter().find(|r| r.id == id).and_then(|r| r.cwd.clone()).unwrap();
    app.rt.update(|s, tx| s.session_mut().open_link("src/store.rs:42", tx));
    assert_eq!(zed_targets(&fleet), [format!("ssh://omarchy/{}/src/store.rs:42", cwd.trim_start_matches('/'))]);
}

#[test]
fn a_remote_delete_names_its_machines_trash_and_an_offline_machines_sessions_stay() {
    let mut app = fleet().start();
    past_grace(&mut app);
    let fleet = app.fleet.clone().unwrap();
    let (here, gone) = (fleet.session("omarchy", 0), fleet.session("build-box", 0));
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.ask_delete_of(vec![here.clone()]);
    });
    app.settle();
    let tree = elements(&app.rt);
    assert_eq!(tree.text("delete-trash"), Some("Its file moves to ~/.claude/.trash/claude-code-manager/ on omarchy."));
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.cancel_delete();
        s.ask_delete_of(vec![here.clone(), gone.clone()]);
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
fn a_delete_asked_of_one_machines_session_never_takes_another_machines_of_that_id() {
    let mut app = fleet().start();
    past_grace(&mut app);
    let fleet = app.fleet.clone().unwrap();
    let theirs = fleet.session("omarchy", 0);
    app.rt.update(|s, _| s.session_mut().ask_delete_of(vec![theirs.clone()]));
    let mut rows = app.rt.state.session().rows().to_vec();
    rows.retain(|r| r.machine == MachineId::Local || r.id == theirs);
    fleet.push_local(ccm_domain::Event::Sessions(rows));
    app.pump_until("This Mac's copy", |rt| rt.state.session().data().machine_of(&theirs) == MachineId::Local);
    app.rt.update(|s, _| s.session_mut().confirm_delete(vec![theirs.clone()]));
    app.settle();
    let asked = |label: &str| fleet.sent_to(label).into_iter().any(|c| matches!(c, Command::Delete { .. }));
    assert!(!asked("This Mac") && !asked("omarchy"));
}

/// What the delete confirm asks, while one is open.
fn asked(app: &crate::support::TestApp) -> Option<String> {
    elements(&app.rt).text("delete-title").map(str::to_owned)
}

#[test]
fn a_delete_confirm_closes_once_every_session_it_asks_about_is_gone_or_moved() {
    let mut app = fleet().start();
    past_grace(&mut app);
    let fleet = app.fleet.clone().unwrap();
    let theirs = [0, 1].map(|at| fleet.session("omarchy", at));
    let of = |app: &crate::support::TestApp, machine: MachineId| -> Vec<_> {
        app.rt.state.session().rows().iter().filter(|r| r.machine == machine).cloned().collect()
    };
    let remote = of(&app, fleet.id_of("omarchy"));
    app.rt.update(|s, _| s.session_mut().ask_delete_of(theirs.to_vec()));
    app.settle();
    assert_eq!(asked(&app).as_deref(), Some("Delete 2 sessions?"));

    let left = |gone: &[SessionId]| Event::Sessions(remote.iter().filter(|r| !gone.contains(&r.id)).cloned().collect());
    fleet.push("omarchy", left(&theirs[..1]));
    app.pump_until("one gone", |rt| rt.state.session().data().row(&theirs[0]).is_none());
    app.settle();
    assert_eq!(asked(&app).as_deref(), Some("Delete 1 session?"), "what is left is still asked about");
    fleet.push("omarchy", left(&theirs));
    app.pump_until("both gone", |rt| rt.state.session().data().row(&theirs[1]).is_none());
    app.settle();
    assert_eq!(asked(&app), None, "nothing is left to delete");

    fleet.push("omarchy", left(&[]));
    app.pump_until("both back", |rt| rt.state.session().data().row(&theirs[1]).is_some());
    app.rt.update(|s, _| s.session_mut().ask_delete_of(vec![theirs[0].clone()]));
    let moved = remote.iter().find(|r| r.id == theirs[0]).cloned();
    fleet.push_local(Event::Sessions(of(&app, MachineId::Local).into_iter().chain(moved).collect()));
    app.pump_until("This Mac's copy", |rt| rt.state.session().data().machine_of(&theirs[0]) == MachineId::Local);
    app.settle();
    assert_eq!(asked(&app), None, "another machine's copy was never asked about");
}

#[test]
fn a_link_to_a_remote_session_opens_it_though_this_macs_router_does_not_know_it() {
    let mut app = fleet().start();
    app.settle();
    let id = app.fleet.clone().unwrap().session("omarchy", 1);
    let url = ccm_domain::DeepLink::Session(id.clone()).to_url();
    app.rt.update(|s, tx| ccm_ui::state::open_url(s, &url, tx));
    app.pump_until("the remote session shown", |rt| rt.state.session().active_id() == Some(&id));
    assert_eq!(app.rt.state.session().link_refused(), None);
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
