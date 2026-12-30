//! The Sessions tab without what automations own: their workspaces' chats, their runs' sessions and every worker below
//! those, promoted, nested or on another machine. Open and Find still show them all.

use ccm_core::persist::ParentsStore;
use ccm_domain::SessionId;
use ccm_domain::backend::meta::SessionMeta;

use super::fixture::*;
use crate::support::{Seed, TestApp, click, cmd, elements, settle, type_text};
use crate::test_app::fleet::Remote;

/// The user's own session, one it spawned that works in an automation's folder, and what the run's session spawned: a
/// worker, that one's, and one kept in the sidebar.
const OWN: &str = "session-2";
const STRAYED: &str = "strayed";
const MORE: [Chat; 8] = [
    CHATS[0],
    CHATS[1],
    CHATS[2],
    CHATS[3],
    (STRAYED, 1, "look at run.py", "Look at run.py", 3 * MIN),
    ("worker", 1, "build it", "Build it", 4 * MIN),
    ("nested", 1, "lint it", "Lint it", 5 * MIN),
    ("kept", 1, "review it", "Review it", 6 * MIN),
];

fn family() -> Seed {
    let edges = |ids: &crate::support::Ids| {
        let of = |name: &str| ids[name].clone();
        [(STRAYED, OWN), ("worker", RESOLVE), ("nested", "worker"), ("kept", RESOLVE)].map(|(child, parent)| (of(child), of(parent)))
    };
    seed(jobs(), &MORE).files(move |config, ids| ParentsStore::new(config.spawn_parents_json()).record_many(edges(ids)).unwrap()).meta(
        |meta, ids| {
            meta.sessions.insert(ids["kept"].clone(), SessionMeta { promoted: true, ..SessionMeta::default() });
        },
    )
}

fn listed(app: &TestApp) -> Vec<String> {
    app.rt.state.session().visible().map(|r| r.id.to_string()).collect()
}

#[test]
fn the_sessions_tab_lists_counts_and_offers_none_of_an_automations_sessions() {
    let mut app = family().start();
    app.poll_until("the marks", |rt| rt.state.session().rows().iter().filter(|r| r.automation.is_some()).count() == MORE.len());
    app.settle();
    let state = app.rt.state.session();
    for (name, ..) in MORE {
        assert!(!listed(&app).contains(&app.id(name).to_owned()), "{name} is an automation's");
        assert!(state.workers.is_apart(&app.sid(name)));
    }
    assert_eq!((state.listed_len(), state.visible_len()), (crate::registry::LISTED, crate::registry::LISTED));
    assert_eq!(state.workers.tally(&app.sid(OWN)), None, "a worker of the user's own that strayed there is not counted");
    assert_eq!(state.workers.listed_attached(), 0);
    let run = state.workers.tally(&app.sid(RESOLVE)).unwrap();
    assert_eq!(run.total, 2, "the run's session keeps its own workers");

    click(&mut app.rt, "filter-project");
    settle(&mut app.rt);
    let offered = elements(&app.rt).texts_under("menu").join("|");
    assert!(offered.contains("Rune Virtualizer") && !offered.contains("Upstream sync"), "{offered}");
    app.rt.update(|s, _| s.session_mut().close_menu());
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    let offered: Vec<String> = app.rt.state.session().menu_items(ccm_ui::state::Menu::NewSession).into_iter().map(|i| i.label).collect();
    assert!(!offered.iter().any(|l| l.contains("Upstream sync") || l.contains("AmiAmi")), "{offered:?}");
}

#[test]
fn open_and_find_still_show_an_automations_sessions() {
    let seed = crate::workers::asking(family(), RESOLVE);
    let mut app = seed.start();
    ask(&mut app);
    cmd(&mut app.rt, '4');
    settle(&mut app.rt);
    assert!(elements(&app.rt).has(&format!("host:{}", app.id(RESOLVE))));
    assert_eq!(app.rt.state.session().visible().filter(|r| r.id == app.sid(RESOLVE)).count(), 0);
    cmd(&mut app.rt, '3');
    settle(&mut app.rt);
    type_text(&mut app.rt, "upstream");
    press_enter(&mut app);
    app.pump_until("the answer", |rt| rt.state.session().find.submitted().is_some() && rt.state.session().find.pending().is_none());
    let id = app.sid(RESOLVE);
    let hits = app.rt.state.session().find.hits();
    assert!(hits.iter().any(|hit| hit.session == id), "{hits:?}");
}

fn press_enter(app: &mut TestApp) {
    crate::support::press(&mut app.rt, rune::Key::Enter, rune::Mods::default());
    settle(&mut app.rt);
}

#[test]
fn a_remote_worker_of_an_automations_session_is_its_own_too() {
    let remote = Remote::new("omarchy").session("web", "Build on Linux", 4 * MIN).session("web", "The user's own", 5 * MIN);
    let mut app = pinned().remotes(vec![remote]).start();
    let fleet = app.fleet.clone().unwrap();
    let [worker, own] = [0, 1].map(|at| fleet.session("omarchy", at));
    app.poll_until("both machines", |rt| {
        let data = rt.state.session().data();
        data.row(&worker).is_some() && data.rows.iter().any(|r| r.automation.is_some())
    });
    let parent = app.sid(RESOLVE);
    let mut rows: Vec<_> = app.rt.state.session().rows().iter().filter(|r| r.id == worker || r.id == own).cloned().collect();
    rows.iter_mut().filter(|r| r.id == worker).for_each(|r| r.spawned_by = Some(parent.clone()));
    fleet.push("omarchy", ccm_domain::Event::Sessions(rows));
    let apart = |id: SessionId| move |rt: &rune::Runtime<ccm_ui::WindowShell>| rt.state.session().workers.is_apart(&id);
    app.pump_until("the remote worker's place", apart(worker.clone()));
    assert!(!listed(&app).contains(&worker.to_string()));
    assert!(listed(&app).contains(&own.to_string()));
}

#[test]
fn a_typed_folder_of_an_automation_starts_nothing_from_sessions() {
    let mut app = pinned().start();
    crate::registry::ready(&mut app);
    let offered = |app: &mut TestApp, path: &std::path::Path| -> Vec<String> {
        click(&mut app.rt, "new-session");
        type_text(&mut app.rt, &path.display().to_string());
        settle(&mut app.rt);
        let labels = app.rt.state.session().menu_items(ccm_ui::state::Menu::NewSession).into_iter().map(|i| i.label).collect();
        crate::support::escape(&mut app.rt);
        labels
    };
    let own = folder(&app.root, 1);
    for path in [own.clone(), own.join("state")] {
        assert_eq!(offered(&mut app, &path), ["Other folder…"], "{}", path.display());
    }
    let other = crate::registry::folder(&app.root, "claims");
    assert!(offered(&mut app, &other)[0].starts_with("Start in "), "another workspace's still does");
}
