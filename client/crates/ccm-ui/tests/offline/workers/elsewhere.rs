//! Workers outside their popover: the Open tab, deletes, the list's filters, global find and a remote machine's.

use ccm_domain::{SessionId, SessionState};
use ccm_ui::list::ProjectPick;
use ccm_ui::state::Menu;
use ccm_ui::state::catalog::GRACE_MS;
use ccm_ui::tokens::glyphs::Status;
use rune::{Key, Mods};

use super::family::{GONE, MIN, ROOT, Worker, family, small, uuid, worker};
use super::{asking, count, listed, prompt, running, status};
use crate::projects::{open_picker, row_key, rows, scroll_to};
use crate::registry::{self, registry_seed};
use crate::support::{CMD, Replay, Seed, TALL, TestApp, click, click_with, cmd, elements, press, settle, type_text};
use crate::test_app::fixtures::{NOW_MS, clone_session};
use crate::test_app::fleet::Remote;

const TURN: &str = "claude-wire/turn-reply";

/// The sessions the list shows, in its order.
fn shown(app: &TestApp) -> Vec<SessionId> {
    app.rt.state.session().visible().map(|r| r.id.clone()).collect()
}

/// A worker of `ROOT` that ran where no other session did.
fn elsewhere(name: &str) -> Worker {
    Worker { project: "elsewhere", ..worker(name, ROOT, MIN) }
}

fn host(app: &TestApp, name: &str) -> String {
    format!("host:{}", app.id(name))
}

#[test]
fn the_open_tab_folds_live_workers_under_their_owner_and_counts_owners() {
    let seed = running(family(small()).size(TALL), "Rows", "end").replay("Header", Replay::new(TURN)).replay(ROOT, Replay::new(TURN));
    let mut app = seed.start();
    prompt(&mut app, "Rows", SessionState::Running);
    prompt(&mut app, "Header", SessionState::Idle);
    cmd(&mut app.rt, '4');
    let (card, tree) = (host(&app, ROOT), elements(&app.rt));
    assert_eq!(tree.text("open-total"), Some("1 open"));
    assert_eq!((tree.text("open-count"), app.rt.state.session().open_badge()), (Some("1"), Some(("1".to_owned(), true))));
    assert_eq!(tree.text_in(&card, "host-workers"), Some("+ 2 workers · 1 running"));
    assert_eq!(tree.text_in(&card, "window"), Some("· not running"), "its own CLI is not up");
    assert!(!tree.has(&host(&app, "Rows")) && tree.label_in(&card, "close").is_none());
    prompt(&mut app, ROOT, SessionState::Idle);
    let tree = elements(&app.rt);
    assert_eq!(tree.text("open-total"), Some("1 open"), "the same card, now with its own");
    assert!(tree.label_in(&card, "close").is_some());
    assert_eq!(app.rt.state.session().open_badge().map(|b| b.1), Some(true), "green for a folded worker");
    click(&mut app.rt, &format!("{card}/name"));
    assert_eq!(app.rt.state.session().active_id(), Some(&app.sid(ROOT)));
}

#[test]
fn close_idle_leaves_a_worker_while_anything_above_it_is_up() {
    let seed = family(small()).size(TALL).replay("Rows", Replay::new(TURN)).replay("Build phase", Replay::new(TURN));
    let mut app = seed.replay("Lint sweep", Replay::new(TURN)).start();
    for name in ["Rows", "Build phase", "Lint sweep"] {
        prompt(&mut app, name, SessionState::Idle);
    }
    let ends = |app: &TestApp| {
        let mut ends = app.rt.state.session().closable_hosts();
        ends.sort();
        ends
    };
    let mut first = vec![app.sid("Build phase"), app.sid("Lint sweep")];
    first.sort();
    assert_eq!(ends(&app), first, "the build phase may prompt its worker again");
    cmd(&mut app.rt, '4');
    click(&mut app.rt, "close-idle");
    let rows = app.sid("Rows");
    app.pump_until("the two to end", |rt| rt.state.session().closable_hosts() == [rows.clone()]);
    let live = app.rt.state.session().activity(&rows).map(|a| a.state);
    assert_eq!(live, Some(SessionState::Idle), "still up, and closable once nothing above it is");
}

#[test]
fn a_busy_worker_protects_its_whole_family_and_kept_subtrees_stay_out_of_the_delete() {
    let mut workers = small();
    workers.push(worker("Kept", ROOT, 20 * MIN));
    workers.push(worker("Under kept", "Kept", 21 * MIN));
    let seed = family(workers).meta(|meta, ids| meta.sessions.get_mut(&ids["Kept"]).unwrap().promoted = true);
    let mut app = running(seed.size(TALL), "Rows", "end").start();
    prompt(&mut app, "Rows", SessionState::Running);
    let row = app.row(ROOT);
    click_with(&mut app.rt, &row, CMD);
    click(&mut app.rt, "bulk-delete");
    let tree = elements(&app.rt);
    assert_eq!(tree.text("delete-title"), Some("Delete 1 session and 5 workers?"));
    assert!(!tree.has(&format!("deleting:{}", app.id("Kept"))) && !tree.has(&format!("deleting:{}", app.id("Under kept"))));
    click(&mut app.rt, "delete-confirm");
    app.pump_until("the family refusal", |rt| elements(rt).has("delete-report"));
    settle(&mut app.rt);
    let report = elements(&app.rt).texts_under("delete-report").join("\n");
    assert!(report.contains("Deleted 0 sessions."), "{report}");
    assert_eq!(report.matches("Not deleted:").count(), 6, "{report}");
    for name in [ROOT, "Build phase", "Docs phase", "Rows", "Header", "Lint sweep"] {
        let id = app.sid(name);
        assert!(app.rt.state.session().data().row(&id).is_some(), "the busy worker protects {name}");
        let title = app.rt.state.session().data().name_of(&id);
        assert!(report.contains(&format!("Not deleted: {title} (")), "{report}");
    }
    assert!(listed(&app.rt, app.id(ROOT)) && !listed(&app.rt, app.id("Rows")));
    assert!(listed(&app.rt, app.id("Kept")) && app.rt.state.session().data().row(&app.sid("Under kept")).is_some());
}

#[test]
fn a_worker_kept_in_another_window_while_its_owners_delete_asks_stays_with_its_own_workers() {
    let mut app = family(small()).size(TALL).start();
    let (_other, mut window) = app.second_window(None);
    let row = app.row(ROOT);
    click_with(&mut app.rt, &row, CMD);
    click(&mut app.rt, "bulk-delete");
    assert_eq!(elements(&app.rt).text("delete-title"), Some("Delete 1 session and 5 workers?"));
    let stay = ["Build phase", "Rows", "Header"].map(|name| app.sid(name));
    let go = [ROOT, "Lint sweep", "Docs phase"].map(|name| app.sid(name));
    // The press lands before this window draws what the other one did.
    window.update(|s, _| s.session_mut().set_promoted(stay[0].clone(), true));
    app.rt.update(|s, _| s.session_mut().confirm_delete(go.iter().chain(&stay).cloned().collect()));
    app.pump_until("the owner and its attached workers gone", |rt| go.iter().all(|id| rt.state.session().data().row(id).is_none()));
    settle(&mut app.rt);
    for id in &stay {
        assert!(app.rt.state.session().data().row(id).is_some(), "{} was deleted", app.rt.state.session().data().name_of(id));
    }
    assert!(listed(&app.rt, stay[0].as_str()), "the kept worker has a row of its own");
    assert!(!elements(&app.rt).has("delete-report"), "what stays was never sent, so nothing was refused");
}

#[test]
fn several_owners_deleted_together_say_how_many_of_each() {
    let mut workers = small();
    workers.push(worker("Darker", "inbox/dark", 9 * MIN));
    let mut app = family(workers).size(TALL).start();
    for name in [ROOT, "inbox/dark"] {
        let row = app.row(name);
        click_with(&mut app.rt, &row, CMD);
    }
    click(&mut app.rt, "bulk-delete");
    assert_eq!(elements(&app.rt).text("delete-title"), Some("Delete 2 sessions and 6 workers?"));
}

#[test]
fn the_name_filter_finds_a_worker_only_once_it_has_a_row_of_its_own() {
    let mut app = family(small()).size(TALL).start();
    click(&mut app.rt, "session-filter");
    type_text(&mut app.rt, "rows");
    settle(&mut app.rt);
    assert_eq!(shown(&app), [], "a worker's name never brings its owner in");
    let rows = app.sid("Rows");
    app.rt.update(|s, _| s.session_mut().set_promoted(rows.clone(), true));
    settle(&mut app.rt);
    assert_eq!(shown(&app), [rows]);
}

#[test]
fn the_work_filter_and_its_menu_follow_a_worker_only_once_it_has_a_row_of_its_own() {
    let mut app = family(vec![elsewhere("Rows"), worker("Header", ROOT, MIN)]).size(TALL).start();
    let offered = |app: &TestApp| {
        [Menu::Project, Menu::DefaultProject].map(|menu| app.rt.state.session().menu_items(menu).iter().any(|i| i.label == "elsewhere"))
    };
    assert_eq!(offered(&app), [false, false], "no row is there to list, in the sidebar's menu or Settings'");
    app.rt.update(|s, _| s.session_mut().set_project(Some(ProjectPick::Name("elsewhere".into()))));
    settle(&mut app.rt);
    assert_eq!(shown(&app), [], "a worker's folder never brings its owner in");
    let rows = app.sid("Rows");
    app.rt.update(|s, _| s.session_mut().set_promoted(rows.clone(), true));
    settle(&mut app.rt);
    assert_eq!(shown(&app), [rows]);
    app.rt.update(|s, _| s.session_mut().set_project(None));
    assert_eq!(offered(&app), [true, true]);
}

#[test]
fn another_machines_worker_is_filtered_as_the_row_it_has() {
    let remote = Remote::new("omarchy").session("beeper-clone", "Their worker", 9 * MIN);
    let mut app = family(vec![worker("Rows", ROOT, MIN)]).remotes(vec![remote]).size(TALL).start();
    let fleet = app.fleet.clone().unwrap();
    let (theirs, root) = (fleet.session("omarchy", 0), app.sid(ROOT));
    app.pump_until("the remote's session", |rt| rt.state.session().data().row(&theirs).is_some());
    let mut row = app.rt.state.session().data().row(&theirs).cloned().unwrap();
    row.spawned_by = Some(root);
    fleet.push("omarchy", ccm_domain::Event::Sessions(vec![row]));
    app.settle();
    app.rt.update(|s, _| s.session_mut().set_project(Some(ProjectPick::Name("beeper-clone".into()))));
    settle(&mut app.rt);
    assert_eq!(shown(&app), std::slice::from_ref(&theirs));
    app.rt.update(|s, _| s.session_mut().set_project(None));
    click(&mut app.rt, "session-filter");
    type_text(&mut app.rt, "their worker");
    settle(&mut app.rt);
    assert_eq!(shown(&app), [theirs]);
}

/// The saved default Work that names `elsewhere`, each way Settings can hold one.
const SAVED: [&str; 2] = ["name", "dir"];

fn saved(kind: &'static str, kept: bool) -> Seed {
    let root = std::rc::Rc::new(std::cell::OnceCell::new());
    let found = std::rc::Rc::clone(&root);
    family(vec![elsewhere("Rows")])
        .and_copy(move |root, _| found.set(root.join("work/elsewhere")).unwrap())
        .settings(move |c| {
            let at = root.get().unwrap().display();
            c.ui.default_project = if kind == "dir" { format!("dir:{at}") } else { "name:elsewhere".into() };
        })
        .meta(move |meta, ids| meta.sessions.get_mut(&ids["Rows"]).unwrap().promoted = kept)
        .size(TALL)
}

#[test]
fn a_saved_work_only_an_attached_worker_ran_in_falls_back_to_all() {
    for kind in SAVED {
        let app = saved(kind, false).start();
        assert_eq!(app.rt.state.session().filters.project, None, "{kind}");
        assert!(listed(&app.rt, app.id(ROOT)), "{kind}: the list is not filtered to nothing");
        let app = saved(kind, true).start();
        assert!(app.rt.state.session().filters.project.is_some(), "{kind}: a kept worker holds it");
        assert_eq!(shown(&app), [app.sid("Rows")], "{kind}");
    }
}

#[test]
fn a_saved_work_waits_to_hear_which_workers_are_kept() {
    for kind in SAVED {
        let mut app = saved(kind, true).late_meta().start();
        app.pump_until("the list and the settings", |rt| {
            let s = rt.state.session();
            !s.rows().is_empty() && s.data().settings.is_some()
        });
        settle(&mut app.rt);
        assert!(app.rt.state.session().filters.project.is_some(), "{kind}: nothing says yet whether it is kept");
        app.fleet.as_ref().unwrap().release();
        let rows = app.sid("Rows");
        app.pump_until("the kept worker", |rt| listed(rt, rows.as_str()));
        assert_eq!(shown(&app), [rows], "{kind}");
    }
}

#[test]
fn a_find_hit_in_a_worker_names_its_owner() {
    let mut app = family(vec![worker("Rows", ROOT, MIN), worker("Orphan", GONE, 2 * MIN)]).size(TALL).start();
    cmd(&mut app.rt, '3');
    type_text(&mut app.rt, "Surface-Raised");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the hits", |rt| rt.state.session().find.pending().is_none() && !rt.state.session().find.hits().is_empty());
    settle(&mut app.rt);
    let hits = app.rt.state.session().find.hits().to_vec();
    let caption = |name: &str| {
        let at = hits.iter().position(|h| h.session == app.sid(name)).unwrap_or_else(|| panic!("no hit in {name}"));
        elements(&app.rt).text_in(&format!("hit-session:{at}"), "worker-of").map(str::to_owned)
    };
    let owner = app.rt.state.session().data().name_of(&app.sid(ROOT));
    assert_eq!(caption("Rows"), Some(format!("worker of {owner}")));
    assert_eq!(caption("Orphan").as_deref(), Some("worker of Deleted session"));
    assert_eq!(caption("inbox/tokens"), None);
    let at = hits.iter().position(|h| h.session == app.sid("Rows")).unwrap();
    click(&mut app.rt, &format!("hit:{at}"));
    cmd(&mut app.rt, '1');
    settle(&mut app.rt);
    assert_eq!(elements(&app.rt).text_in(&app.row(ROOT), "viewing"), Some("viewing Rows"));
}

/// A remote whose daemon says no wait's start: this window's first sight of the wait counts.
#[test]
fn a_remotes_workers_group_there_and_a_wait_it_does_not_date_still_escalates() {
    let remote = Remote::new("omarchy")
        .session("beeper-clone", "Ship the bridge", 9 * MIN)
        .live(SessionState::Running)
        .session("beeper-clone", "Check the bridge", 8 * MIN)
        .live(SessionState::AwaitingInput)
        .spawned_by(0);
    let mut app = Seed::new().copied().remotes(vec![remote]).size(TALL).start();
    app.pump_until("the remote's sessions named", |rt| {
        rt.state.session().visible().any(|r| rt.state.session().data().name_of(&r.id) == "Ship the bridge")
    });
    settle(&mut app.rt);
    let find = |app: &TestApp, name: &str| {
        app.rt.state.session().rows().iter().find(|r| app.rt.state.session().data().name_of(&r.id) == name).unwrap().id.clone()
    };
    let (owner, waits) = (find(&app, "Ship the bridge"), find(&app, "Check the bridge"));
    assert!(!listed(&app.rt, waits.as_str()));
    let row = format!("session:{owner}");
    assert_eq!(elements(&app.rt).label_in(&row, "status"), Some("running"));
    let from = app.now_ms();
    app.pump_until("the wait to reach the user", |rt| elements(rt).label_in(&row, "status") == Some("waiting for you"));
    assert!(app.now_ms() - from <= 125_000);
    app.rt.update(|s, _| s.session_mut().set_promoted(waits.clone(), true));
    settle(&mut app.rt);
    assert!(listed(&app.rt, waits.as_str()), "kept through the machines' merged meta");
    app.rt.update(|s, _| s.session_mut().set_promoted(waits.clone(), false));
    app.fleet.as_ref().unwrap().set_online("omarchy", false);
    app.settle();
    app.advance_clock(GRACE_MS + 1);
    app.settle();
    assert_eq!(elements(&app.rt).label_in(&row, "status"), Some("offline"), "nothing out of reach runs or asks");
}

#[test]
fn a_waiting_workers_owner_leads_the_list_over_an_unread_one() {
    let mut app = asking(family(small()).size(TALL), "Header").start();
    prompt(&mut app, "Header", SessionState::AwaitingInput);
    app.advance_clock(MIN);
    app.land_turn("inbox/store");
    let order: Vec<_> = app.rt.state.session().visible().take(2).map(|r| r.id.clone()).collect();
    assert_eq!(order, [app.sid(ROOT), app.sid("inbox/store")]);
    assert_eq!((count(&app, ROOT).as_deref(), status(&app, ROOT).as_deref()), (Some("1 waiting"), Some("waiting for you")));
}

#[test]
fn the_work_picker_lights_where_the_rows_are_and_never_where_only_attached_workers_run() {
    const BENCH: &str = "Bench worker";
    const ALONE: &str = "Worker alone";
    // The one session in Rune Virtualizer works for the one in Checkout timeout.
    const RUNE: &str = "session-4";
    let seed = registry_seed().files(|config, ids| {
        let root = std::path::Path::new(&ids["registry-root"]);
        let parents = ccm_core::persist::ParentsStore::new(config.spawn_parents_json());
        for (name, folder) in [(BENCH, "scratch/rune-bench"), (ALONE, "scratch/alone")] {
            clone_session("inbox/tokens", root, &uuid(name), &root.join(folder), NOW_MS - MIN);
            parents.record(&uuid(name), &ids["session-5"]).unwrap();
        }
        parents.record(&ids[RUNE], &ids["session-5"]).unwrap();
    });
    let mut app = registry::start(seed.replay_any(Replay::new(TURN).hold("end", crate::support::BEFORE_RESULT)));
    for name in [BENCH, ALONE] {
        app.ids.insert(name.into(), uuid(name));
    }
    for name in [BENCH, ALONE, RUNE] {
        prompt(&mut app, name, SessionState::Running);
    }
    let dot = |app: &TestApp, name: &str| rows(app).iter().find(|r| r.label.name == name).unwrap_or_else(|| panic!("no {name}")).status;
    open_picker(&mut app);
    assert_eq!(dot(&app, "Checkout timeout"), Some(Status::Background), "their owner's row says they work");
    assert_eq!(dot(&app, "Rune Virtualizer"), None);
    let other = row_key(&app, "Other");
    scroll_to(&mut app.rt, &other);
    click(&mut app.rt, &other.replace("menu-item", "project-fold"));
    let strays: Vec<_> = rows(&app).into_iter().skip_while(|r| r.label.name != "Other").collect();
    assert_eq!(strays[0].count.as_deref(), Some("2 unregistered folders"));
    assert!(!strays.iter().any(|r| r.label.name.ends_with("scratch/alone")), "a folder only workers ran in is no row");
    let bench = strays.iter().find(|r| r.label.name.ends_with("scratch/rune-bench")).unwrap();
    assert_eq!(bench.status, None);
    let rune = app.sid(RUNE);
    app.rt.update(|s, _| s.session_mut().set_promoted(rune, true));
    settle(&mut app.rt);
    assert_eq!(dot(&app, "Rune Virtualizer"), Some(Status::Running), "a kept worker lights its own");
}

/// An id nothing lists reads as This Mac's, and one a remote's orphans name as their parent stands for a deleted one there.
#[test]
fn a_session_that_vanished_under_its_delete_confirm_never_takes_another_machines_orphans() {
    let remote = Remote::new("omarchy").session("beeper-clone", "Their orphan", 9 * MIN);
    let mut app = family(vec![worker("Rows", ROOT, MIN)]).remotes(vec![remote]).size(TALL).start();
    let fleet = app.fleet.clone().unwrap();
    let (theirs, root, rows) = (fleet.session("omarchy", 0), app.sid(ROOT), app.sid("Rows"));
    app.pump_until("the remote's session", |rt| rt.state.session().data().row(&theirs).is_some());
    let mut orphan = app.rt.state.session().data().row(&theirs).cloned().unwrap();
    orphan.spawned_by = Some(root.clone());
    fleet.push("omarchy", ccm_domain::Event::Sessions(vec![orphan]));
    app.settle();
    app.rt.update(|s, _| s.session_mut().ask_delete_of(vec![root.clone()]));
    app.settle();
    assert_eq!(elements(&app.rt).text("delete-title"), Some("Delete 1 session and 1 worker?"));

    let here = app.rt.state.session().rows().iter().filter(|r| r.machine == ccm_domain::MachineId::Local);
    let left = here.filter(|r| r.id != root && r.id != rows).cloned().collect();
    fleet.push_local(ccm_domain::Event::Sessions(left));
    app.pump_until("the family gone", |rt| rt.state.session().data().row(&root).is_none());
    app.settle();
    assert_eq!(elements(&app.rt).text("delete-title"), None);
    app.rt.update(|s, _| s.session_mut().ask_delete_of(vec![root.clone()]));
    app.rt.update(|s, _| s.session_mut().confirm_delete(vec![theirs.clone()]));
    app.settle();
    let deletes = |label: &str| fleet.sent_to(label).iter().any(|c| matches!(c, ccm_core::Command::Delete { .. }));
    assert!(!deletes("omarchy") && !deletes("This Mac"), "it was asked of a session here");
}

#[test]
fn deleting_a_session_another_machine_also_lists_takes_only_its_own_machines_workers() {
    let remote = Remote::new("omarchy").session("beeper-clone", "Their worker", 9 * MIN).session("beeper-clone", "Their copy", 8 * MIN);
    let mut app = family(vec![worker("Rows", ROOT, MIN)]).remotes(vec![remote]).size(TALL).start();
    let fleet = app.fleet.clone().unwrap();
    let (theirs, copy, root) = (fleet.session("omarchy", 0), fleet.session("omarchy", 1), app.sid(ROOT));
    app.pump_until("the remote's sessions", |rt| rt.state.session().data().row(&copy).is_some());
    let mut rows: Vec<_> = app.rt.state.session().rows().iter().filter(|r| r.id == theirs || r.id == copy).cloned().collect();
    for row in &mut rows {
        if row.id == theirs { row.spawned_by = Some(root.clone()) } else { row.id = root.clone() }
    }
    fleet.push("omarchy", ccm_domain::Event::Sessions(rows));
    app.pump_until("the shared id", |rt| rt.state.session().data().row(&copy).is_none());
    settle(&mut app.rt);
    assert!(listed(&app.rt, theirs.as_str()), "a row of its own, not This Mac's worker");
    let row = app.row(ROOT);
    click_with(&mut app.rt, &row, CMD);
    click(&mut app.rt, "bulk-delete");
    assert_eq!(elements(&app.rt).text("delete-title"), Some("Delete 1 session and 1 worker?"));
    click(&mut app.rt, "delete-confirm");
    let deletes = |label: &str| fleet.sent_to(label).iter().filter(|c| matches!(c, ccm_core::Command::Delete { .. })).count();
    assert_eq!((deletes("This Mac"), deletes("omarchy")), (1, 0));
}
