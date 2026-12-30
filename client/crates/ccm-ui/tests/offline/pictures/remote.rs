//! This Mac beside `omarchy` (answering) and `build-box` (offline past its grace), as `remote::fleet` seeds them.

use super::Case;
use crate::remote::{fleet, fleet_live, past_grace};
use ccm_domain::{MachineErrorKind, MachineStatus};
use ccm_ui::state::Menu;
use rune::{Key, Mods};

use crate::support::{TestApp, click, press, type_text};

pub const CASES: [Case; 10] = [
    Case { name: "remote-sidebar", seed: fleet, setup: offline, shows: &["machine", "filter-machine"], sidebar: true },
    Case { name: "remote-machine-menu", seed: fleet, setup: machine_menu, shows: &["menu", "menu-items"], sidebar: true },
    Case { name: "remote-new-menu", seed: fleet, setup: new_menu, shows: &["menu", "menu-items"], sidebar: true },
    Case { name: "remote-browser", seed: fleet, setup: browser, shows: &["menu", "browse-machine", "browse-hints"], sidebar: true },
    Case { name: "remote-open", seed: fleet_live, setup: open_tab, shows: &["hosts", "group-machine", "hosts-offline"], sidebar: true },
    Case {
        name: "remote-offline-composer",
        seed: fleet,
        setup: offline_composer,
        shows: &["machine-offline", "machine-retry", "draft-held", "composer"],
        sidebar: false,
    },
    Case { name: "remote-reconnecting", seed: fleet, setup: reconnecting, shows: &["activity-reconnecting"], sidebar: false },
    Case { name: "remote-details", seed: fleet, setup: details, shows: &["details", "details-machine", "details-cwd"], sidebar: false },
    Case {
        name: "remote-refused",
        seed: fleet,
        setup: refused,
        shows: &["details", "details-machine", "details-machine-why", "details-cwd"],
        sidebar: false,
    },
    Case { name: "remote-start", seed: fleet, setup: remote_start, shows: &["start-machine", "start-folder"], sidebar: false },
];

fn offline(app: &mut TestApp, _: (f32, f32)) {
    past_grace(app);
}

fn machine_menu(app: &mut TestApp, _: (f32, f32)) {
    past_grace(app);
    click(&mut app.rt, "filter-machine");
}

fn new_menu(app: &mut TestApp, _: (f32, f32)) {
    past_grace(app);
    click(&mut app.rt, "new-session");
}

/// The browser at `~/my/Dev/` on omarchy, its Start row highlighted.
fn browser(app: &mut TestApp, _: (f32, f32)) {
    past_grace(app);
    click(&mut app.rt, "new-session");
    let at = app.rt.state.session().menu_items(Menu::NewSession).iter().position(|i| i.label == "Browse omarchy…").unwrap_or(0);
    app.rt.update(|s, _| s.session_mut().menu.cursor = at);
    press(&mut app.rt, Key::Enter, Mods::default());
    type_text(&mut app.rt, "my/Dev/");
    app.pump_until("~/my/Dev listed", |rt| rt.state.session().menu_items(Menu::Browse).len() > 2);
}

/// A new session's start screen in a folder on omarchy.
fn remote_start(app: &mut TestApp, size: (f32, f32)) {
    browser(app, size);
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the start screen", |rt| rt.state.session().chat_start().is_some());
}

fn open_tab(app: &mut TestApp, _: (f32, f32)) {
    app.send("inbox/dark", "Which one?");
    app.until_host("inbox/dark", ccm_domain::SessionState::AwaitingInput);
    past_grace(app);
    crate::support::cmd(&mut app.rt, '4');
}

fn show(app: &mut TestApp, label: &str, at: usize) {
    let id = app.fleet.clone().map(|f| f.session(label, at));
    app.rt.update(|s, _| s.session_mut().select(&id.unwrap_or_else(|| panic!("no fleet"))));
    app.settle();
}

fn offline_composer(app: &mut TestApp, _: (f32, f32)) {
    past_grace(app);
    show(app, "build-box", 1);
}

fn reconnecting(app: &mut TestApp, _: (f32, f32)) {
    show(app, "omarchy", 1);
    if let Some(f) = app.fleet.clone() {
        f.set_online("omarchy", false);
    }
    app.settle();
    app.advance_clock(ccm_ui::state::catalog::QUIET_MS + 1);
    app.settle();
}

fn details(app: &mut TestApp, _: (f32, f32)) {
    show(app, "omarchy", 0);
    click(&mut app.rt, "header-details");
}

/// Details of a session on a machine whose SSH refused the sign-in, its reason long enough to wrap.
fn refused(app: &mut TestApp, _: (f32, f32)) {
    show(app, "build-box", 0);
    if let Some(f) = app.fleet.clone() {
        let message = "zilly@build-box.tailnet.example: Permission denied (publickey,password,keyboard-interactive).".into();
        f.report("build-box", MachineStatus::Error { kind: MachineErrorKind::Auth, message });
    }
    app.settle();
    click(&mut app.rt, "header-details");
}
