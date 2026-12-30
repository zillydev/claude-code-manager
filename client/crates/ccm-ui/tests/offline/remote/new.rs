//! "+ New" beside remotes: recent folders merged across the machines that answer, an offline machine's projects shown
//! but out of reach, and a remote's folders browsed in place over `ListDirs`, a session started there.

use ccm_core::Command;
use ccm_ui::state::{Menu, MenuItem, Pick};
use rune::{Key, Mods};

use super::{fleet, past_grace};
use crate::support::{TestApp, click, press, settle, type_text};

fn new_menu(app: &mut TestApp) -> Vec<MenuItem> {
    past_grace(app);
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    app.rt.state.session().menu_items(Menu::NewSession)
}

fn said(items: &[MenuItem], section: Option<&str>) -> Vec<(String, Option<String>, bool)> {
    items.iter().filter(|i| i.section.as_deref() == section).map(|i| (i.label.clone(), i.detail.clone(), i.enabled)).collect()
}

#[test]
fn recent_merges_the_machines_that_answer_and_an_offline_ones_projects_cannot_be_picked() {
    let mut app = fleet().start();
    let items = new_menu(&mut app);
    let recent = said(&items, Some("Recent"));
    assert_eq!(recent[0], ("~/my/Dev/claude-manager".into(), Some("omarchy".into()), true), "{recent:?}");
    assert_eq!(recent[1], ("~/my/Dev/beeper-clone".into(), Some("omarchy".into()), true));
    assert!(recent.iter().all(|(_, detail, _)| detail.as_deref() != Some("build-box")), "an offline machine has no recent folder");
    let projects = said(&items, Some("Folders"));
    assert!(projects.contains(&("dotfiles".into(), Some("build-box · offline".into()), false)), "{projects:?}");
    let managers: Vec<_> = projects.iter().filter(|(l, ..)| l == "claude-manager").collect();
    assert_eq!(managers.len(), 2, "one name across machines lists each machine's folder");
    assert!(managers.iter().any(|(_, d, _)| d.as_deref() == Some("This Mac")), "This Mac says so only where names collide");
    let tail = said(&items, None);
    let tail: Vec<_> = tail.iter().rev().take(3).rev().collect();
    assert_eq!(
        tail,
        [
            &("Other folder…".into(), Some("This Mac".into()), true),
            &("Browse omarchy…".into(), Some("→".into()), true),
            &("Browse build-box…".into(), Some("offline".into()), false)
        ]
    );
}

#[test]
fn the_keys_step_over_an_offline_machines_rows() {
    let mut app = fleet().start();
    let items = new_menu(&mut app);
    for _ in 0..items.len() + 2 {
        press(&mut app.rt, Key::Down, Mods::default());
        let at = app.rt.state.session().menu.cursor;
        assert!(items[at].enabled, "the highlight landed on {:?}", items[at].label);
    }
    assert_eq!(items[app.rt.state.session().menu.cursor].label, "Browse omarchy…", "the last row it can reach");
}

fn browse_omarchy(app: &mut TestApp) {
    let items = new_menu(app);
    let at = items.iter().position(|i| i.label == "Browse omarchy…").unwrap();
    app.rt.update(|s, _| s.session_mut().menu.cursor = at);
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("omarchy's home listed", |rt| rt.state.session().menu_items(Menu::Browse).len() > 2);
}

fn browsing(app: &TestApp) -> Vec<(String, Option<String>)> {
    app.rt.state.session().menu_items(Menu::Browse).into_iter().map(|i| (i.label, i.detail)).collect()
}

#[test]
fn a_remote_browses_inline_and_starts_a_session_in_the_folder_it_lands_on() {
    let mut app = fleet().start();
    browse_omarchy(&mut app);
    assert_eq!(app.rt.state.session().open_menu_kind(), Some(Menu::Browse));
    assert_eq!(app.rt.state.session().menu.query.text, "~/");
    assert_eq!(browsing(&app)[0], ("Start in ~".into(), Some("omarchy".into())));
    type_text(&mut app.rt, "my");
    press(&mut app.rt, Key::Tab, Mods::default());
    app.pump_until("~/my listed", |rt| rt.state.session().menu_items(Menu::Browse).iter().any(|i| i.label == "Dev"));
    assert_eq!(app.rt.state.session().menu.query.text, "~/my/", "Tab completes the folder");
    let dev = app.rt.state.session().menu_items(Menu::Browse).iter().position(|i| i.label == "Dev").unwrap();
    app.rt.update(|s, _| s.session_mut().menu.cursor = dev);
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("~/my/Dev listed", |rt| rt.state.session().menu_items(Menu::Browse).len() > 2);
    assert_eq!(app.rt.state.session().menu.cursor, 0, "Return enters and the highlight goes back to Start");
    assert_eq!(
        browsing(&app),
        [
            ("Start in ~/my/Dev".into(), Some("omarchy".into())),
            ("beeper-clone".into(), Some("git · main".into())),
            ("claude-manager".into(), Some("git · remote-m1".into())),
            ("dotfiles".into(), Some("git · main".into())),
            ("scratch".into(), None),
            ("Switchboard".into(), Some("git · deploy".into())),
        ]
    );
    type_text(&mut app.rt, "scr");
    press(&mut app.rt, Key::Tab, Mods::default());
    assert_eq!(app.rt.state.session().menu.query.text, "~/my/Dev/scratch/");
    press(&mut app.rt, Key::Backspace, Mods::default());
    assert_eq!(app.rt.state.session().menu.query.text, "~/my/Dev/", "Backspace at a segment's start goes up");
    press(&mut app.rt, Key::Enter, Mods::default());
    let fleet = app.fleet.clone().unwrap();
    let asked = fleet.sent_to("omarchy");
    let started = asked.iter().find_map(|c| if let Command::NewSession { cwd, .. } = c { Some(cwd.clone()) } else { None });
    assert!(started.is_some_and(|cwd| cwd.ends_with("/my/Dev")), "the session starts on omarchy: {asked:?}");
    app.pump_until("the new remote session", |rt| {
        rt.state.session().active_id().is_some_and(|id| !rt.state.session().rows().iter().any(|r| &r.id == id))
    });
    let id = app.rt.state.session().active_id().cloned().unwrap();
    assert_eq!(app.rt.state.session().data().machine_of(&id), fleet.id_of("omarchy"));
}

#[test]
fn escape_goes_back_to_new() {
    let mut app = fleet().start();
    browse_omarchy(&mut app);
    press(&mut app.rt, Key::Escape, Mods::default());
    assert_eq!(app.rt.state.session().open_menu_kind(), Some(Menu::NewSession));
    assert!(app.rt.state.session().menu_items(Menu::NewSession).iter().any(|i| matches!(i.pick, Pick::Browse(_))));
}
