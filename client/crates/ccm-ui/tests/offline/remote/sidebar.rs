//! The unified list: remote rows say their machine, an offline one's rows dim and drop to the rest, and the Machine
//! filter narrows to one machine.

use ccm_domain::MachineId;

use ccm_ui::state::session_list::row_key;

use super::{fleet, past_grace};
use crate::support::{click, menu_item};

#[test]
fn remote_rows_say_their_machine_and_this_mac_says_none() {
    let mut app = fleet().start();
    app.settle();
    let fleet = app.fleet.clone().unwrap();
    let waiting = fleet.session("omarchy", 0);
    let row = app.rt.state.session().rows().iter().find(|r| r.id == waiting).cloned().unwrap();
    assert_ne!(row.machine, MachineId::Local);
    let elements = crate::support::elements(&app.rt);
    assert_eq!(elements.text_in(&row_key(&waiting), "machine"), Some("· omarchy"));
    let local = app.rt.state.session().visible().find(|r| r.machine == MachineId::Local).cloned().unwrap();
    assert_eq!(elements.text_in(&row_key(&local.id), "machine"), None, "This Mac is never labelled");
}

#[test]
fn an_offline_remotes_running_row_drops_to_the_rest_as_a_ring_and_its_waiting_peer_stays_on_top() {
    let mut app = fleet().start();
    app.settle();
    let fleet = app.fleet.clone().unwrap();
    let stale = fleet.session("build-box", 1);
    let waiting = fleet.session("omarchy", 0);
    let first = |app: &crate::support::TestApp| app.rt.state.session().visible().next().map(|r| r.id.clone());
    assert_eq!(first(&app), Some(waiting.clone()), "a remote's waiting session tops the list");
    let row = app.rt.state.session().rows().iter().find(|r| r.id == stale).cloned().unwrap();
    assert_eq!(app.rt.state.session().row_status(&row), ccm_ui::tokens::glyphs::Status::Running, "within the grace it still runs");
    past_grace(&mut app);
    let row = app.rt.state.session().rows().iter().find(|r| r.id == stale).cloned().unwrap();
    assert_eq!(app.rt.state.session().row_status(&row), ccm_ui::tokens::glyphs::Status::Offline);
    let order: Vec<_> = app.rt.state.session().visible().map(|r| r.id.clone()).collect();
    let running = fleet.session("omarchy", 1);
    let at = |id| order.iter().position(|o| *o == id).unwrap();
    assert!(at(stale.clone()) > at(running), "the offline row left the running tier");
    fleet.set_online("build-box", true);
    app.settle();
    let row = app.rt.state.session().rows().iter().find(|r| r.id == stale).cloned().unwrap();
    assert_eq!(app.rt.state.session().row_status(&row), ccm_ui::tokens::glyphs::Status::Running);
}

#[test]
fn the_machine_filter_lists_every_machine_and_narrows_to_one() {
    let mut app = fleet().start();
    app.settle();
    past_grace(&mut app);
    click(&mut app.rt, "filter-machine");
    let items = app.rt.state.session().menu_items(ccm_ui::state::Menu::Machine);
    let labels: Vec<(&str, Option<&str>)> = items.iter().map(|i| (i.label.as_str(), i.detail.as_deref())).collect();
    assert_eq!(labels, [("All machines", None), ("This Mac", None), ("omarchy", None), ("build-box", Some("offline"))]);
    let at = menu_item(&app.rt, "omarchy");
    click(&mut app.rt, &at);
    let fleet = app.fleet.clone().unwrap();
    let omarchy = app.rt.state.session().data().machine_of(&fleet.session("omarchy", 0));
    assert!(app.rt.state.session().visible().all(|r| r.machine == omarchy));
    assert_eq!(app.rt.state.session().visible().count(), 2);
}

#[test]
fn no_remote_draws_no_machine_filter_and_no_caption() {
    let mut app = crate::support::Seed::new().start();
    app.settle();
    let elements = crate::support::elements(&app.rt);
    assert!(!elements.has("filter-machine"));
    assert!(!elements.has("machine"));
}

#[test]
fn the_name_box_matches_a_machines_name() {
    let mut app = fleet().start();
    app.settle();
    click(&mut app.rt, "session-filter");
    crate::support::type_text(&mut app.rt, "build-b");
    app.settle();
    let fleet = app.fleet.clone().unwrap();
    let ids: Vec<_> = app.rt.state.session().visible().map(|r| r.id.clone()).collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&fleet.session("build-box", 0)));
}

#[test]
fn the_open_badge_counts_only_the_hosts_of_machines_that_answer() {
    let mut app = fleet().start();
    app.until_heard("build-box's last-known host counted in its grace", |rt| {
        rt.state.session().open_badge().is_some_and(|(n, _)| n == "3")
    });
    past_grace(&mut app);
    assert_eq!(app.rt.state.session().open_badge().map(|(n, _)| n), Some("2".to_owned()));
    let machines: Vec<String> =
        app.rt.state.session().open_hosts().iter().map(|h| app.rt.state.session().data().label_of(&h.machine)).collect();
    assert_eq!(machines, ["omarchy", "omarchy"]);
}
