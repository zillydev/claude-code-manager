//! The shell's tabs and keymap through Rune's real input paths: a click on each tab, and each shortcut with nothing
//! focused (`AppSpec::on_key`) and with a field focused (the root's preview); a pane keeps its state across switches;
//! ⌘B collapses and brings the sidebar back; ⌘, opens Settings and Escape closes it; Escape in a sidebar field never
//! reaches the open session's turn.

use ccm_ui::State;
use ccm_ui::state::Tab;
use rune::Runtime;

use crate::support::{
    INTERRUPT, Seed, TALL, TestApp, click, cmd, cmd_shift, elements, escape, focused, inbox, stoppable, stops_reach, stored_settings,
    type_text,
};

/// `inbox/login`'s turn running until a Stop, with `inbox`'s tags for the find field to offer.
fn running() -> TestApp {
    stoppable(inbox().size(TALL), "inbox/login")
}

/// How many Stops fixture `name`'s CLI has been sent, read once everything sent before now is on its wire.
fn stops(app: &mut TestApp, name: &str) -> usize {
    app.barrier(name);
    app.wire(name).matches(INTERRUPT).count()
}

/// The panes on screen, so a test sees exactly one.
fn panes(rt: &Runtime<State>) -> Vec<Tab> {
    let tree = elements(rt);
    Tab::ALL.into_iter().filter(|t| tree.has(t.pane())).collect()
}

/// The shortcut for each tab, and the field it focuses.
fn shortcut(rt: &mut Runtime<State>, tab: Tab) {
    match tab {
        Tab::Sessions => cmd(rt, '1'),
        Tab::Bookmarks => cmd(rt, '2'),
        Tab::Find => cmd(rt, '3'),
        Tab::Open => cmd(rt, '4'),
    }
}

#[test]
fn a_click_on_each_tab_shows_its_pane() {
    let mut app = TestApp::read_only();
    let rt = &mut app.rt;
    assert_eq!(panes(rt), [Tab::Sessions]);
    for tab in [Tab::Bookmarks, Tab::Find, Tab::Open, Tab::Sessions] {
        click(rt, tab.key());
        assert_eq!(panes(rt), [tab]);
    }
    assert_eq!(focused(rt), None, "tab buttons take no focus on a click, so shortcuts still reach the window");
}

#[test]
fn every_shortcut_switches_tabs_with_nothing_focused() {
    let mut app = TestApp::read_only();
    let rt = &mut app.rt;
    for tab in [Tab::Open, Tab::Bookmarks, Tab::Sessions, Tab::Open] {
        assert_eq!(focused(rt), None, "before {tab:?}");
        shortcut(rt, tab);
        assert_eq!(panes(rt), [tab]);
    }
    cmd_shift(rt, 'f');
    assert_eq!(panes(rt), [Tab::Find]);
    assert_eq!(focused(rt).as_deref(), Some("find-field"), "⇧⌘F focuses the query");
}

#[test]
fn every_shortcut_switches_tabs_from_a_focused_field() {
    for tab in [Tab::Bookmarks, Tab::Find, Tab::Open] {
        let mut app = TestApp::read_only();
        let rt = &mut app.rt;
        click(rt, "session-filter");
        assert_eq!(focused(rt).as_deref(), Some("session-filter"));
        shortcut(rt, tab);
        assert_eq!(panes(rt), [tab], "{tab:?} from the name box");
    }
    let mut app = TestApp::read_only();
    let rt = &mut app.rt;
    cmd(rt, '3');
    assert_eq!(focused(rt).as_deref(), Some("find-field"), "⌘3 focuses the query too");
    cmd(rt, '1');
    assert_eq!(panes(rt), [Tab::Sessions], "⌘1 from the find field");
    click(rt, "session-filter");
    cmd_shift(rt, 'f');
    assert_eq!((panes(rt), focused(rt).as_deref()), (vec![Tab::Find], Some("find-field")));
}

#[test]
fn the_find_shortcut_takes_the_keys_typed_after_it() {
    let mut app = TestApp::read_only();
    let rt = &mut app.rt;
    cmd_shift(rt, 'f');
    type_text(rt, "flaky");
    assert_eq!(rt.state.find.query.text, "flaky");
}

#[test]
fn a_pane_keeps_its_state_across_switches() {
    let mut app = TestApp::read_only();
    let login = app.id("inbox/login").to_owned();
    let rt = &mut app.rt;
    click(rt, "session-filter");
    type_text(rt, "one run in ten");
    assert_eq!(elements(rt).session_rows(), std::slice::from_ref(&login));
    cmd(rt, '2');
    cmd(rt, '1');
    assert_eq!(rt.state.filters.text.text, "one run in ten");
    assert_eq!(elements(rt).session_rows(), [login], "the list is still filtered");
}

#[test]
fn cmd_b_collapses_the_sidebar_and_brings_it_back_and_remembers_it() {
    let mut app = Seed::new().empty().start();
    // Every write landed once the file holds what the window holds.
    let saved = |app: &mut TestApp, collapsed: bool| {
        let config = app.config.clone();
        let stored = move |rt: &Runtime<State>| {
            let file = ccm_core::persist::ConfigStore::new(config.config_json()).load();
            rt.state.config() == &file && file.ui.sidebar_collapsed == collapsed
        };
        app.pump_until("the saved sidebar", stored);
        stored_settings(app).ui.sidebar_collapsed
    };
    cmd(&mut app.rt, 'b');
    let tree = elements(&app.rt);
    assert!(!tree.has("sidebar") && !tree.has("sidebar-handle"));
    assert!(tree.has("sidebar-rail") && tree.has("sidebar-expand"), "a rail keeps the way back");
    assert!(saved(&mut app, true));
    app.pump_until("the stored settings back", |rt| rt.state.config().ui.sidebar_collapsed);
    click(&mut app.rt, "sidebar-expand");
    assert!(elements(&app.rt).has("sidebar"));
    assert!(!saved(&mut app, false));
    cmd(&mut app.rt, 'b');
    assert!(saved(&mut app, true));
    cmd(&mut app.rt, '4');
    assert_eq!(panes(&app.rt), [Tab::Open], "a tab shortcut brings a collapsed sidebar back");
    assert!(!saved(&mut app, false));
    cmd(&mut app.rt, '1');
    click(&mut app.rt, "sidebar-collapse");
    assert!(!elements(&app.rt).has("sidebar"), "the button beside the name box hides it too");
    assert!(saved(&mut app, true));
}

#[test]
fn cmd_comma_opens_settings_and_escape_closes_it_wherever_focus_was() {
    let mut app = TestApp::read_only();
    let rt = &mut app.rt;
    cmd(rt, ',');
    assert!(elements(rt).has("settings"));
    escape(rt);
    assert!(!elements(rt).has("settings"));
    assert!(rt.state.overlays.layers().is_empty());

    click(rt, "session-filter");
    cmd(rt, ',');
    assert!(elements(rt).has("settings"));
    escape(rt);
    assert!(!elements(rt).has("settings"), "Escape closes the dialog opened from a focused field");

    click(rt, "open-settings");
    assert!(elements(rt).has("settings"));
    cmd(rt, '2');
    assert_eq!(panes(rt), [Tab::Bookmarks], "the dialog's own preview routes shortcuts");
    click(rt, "settings-close");
    assert!(!elements(rt).has("settings"));
}

#[test]
fn escape_with_nothing_to_close_passes() {
    let mut app = TestApp::read_only();
    let rt = &mut app.rt;
    let before = rt.state.esc_snapshot();
    escape(rt);
    assert_eq!(rt.state.esc_snapshot(), before);
}

#[test]
fn escape_clears_the_multi_selection_before_it_stops_a_turn() {
    let mut app = running();
    let row = app.row("inbox/login");
    click(&mut app.rt, &row);
    app.rt.update(|s, _| {
        let id = s.rows()[1].id.clone();
        s.toggle_selected(&id);
    });
    escape(&mut app.rt);
    assert!(app.rt.state.selection().is_empty());
    assert_eq!(stops(&mut app, "inbox/login"), 0, "the selection took that Escape");
    escape(&mut app.rt);
    stops_reach(&mut app, "inbox/login", 1);
    app.until_host("inbox/login", ccm_domain::SessionState::Idle);
}

#[test]
fn cmd_period_stops_the_running_turn_and_nothing_once_idle() {
    let mut app = running();
    cmd(&mut app.rt, '.');
    assert_eq!(stops(&mut app, "inbox/login"), 0, "no session open, nothing to stop");
    let (login, dark) = (app.row("inbox/login"), app.row("inbox/dark"));
    click(&mut app.rt, &login);
    cmd(&mut app.rt, '.');
    stops_reach(&mut app, "inbox/login", 1);
    app.until_host("inbox/login", ccm_domain::SessionState::Idle);
    click(&mut app.rt, &dark);
    cmd(&mut app.rt, '.');
    assert_eq!(stops(&mut app, "inbox/login"), 1, "an idle session has no turn to stop");
}

#[test]
fn escape_in_a_sidebar_field_never_stops_the_open_sessions_turn() {
    let mut app = running();
    let row = app.row("inbox/login");
    click(&mut app.rt, &row);
    click(&mut app.rt, "session-filter");
    type_text(&mut app.rt, "flaky");
    escape(&mut app.rt);
    cmd(&mut app.rt, '3');
    type_text(&mut app.rt, "tag:");
    escape(&mut app.rt);
    escape(&mut app.rt);
    assert_eq!(stops(&mut app, "inbox/login"), 0, "Escape leaving the filter or the find field leaves the turn running");
    app.rt.update(|_, tx| tx.blur());
    app.rt.frame(0.0);
    escape(&mut app.rt);
    stops_reach(&mut app, "inbox/login", 1);
}
