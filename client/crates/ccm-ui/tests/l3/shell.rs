//! The shell's tabs and keymap through Rune's real input paths: a click on each tab, and each shortcut with nothing
//! focused (`AppSpec::on_key`) and with a field focused (the root's preview); a pane keeps its state across switches;
//! ⌘B collapses and brings the sidebar back; ⌘, opens Settings and Escape closes it; Escape in a sidebar field never
//! reaches the open session's turn.

use std::sync::Arc;

use ccm_core::fake::SESSION_IDS;
use ccm_core::{Command, FakeBackend};
use ccm_domain::backend::ChatCommand;
use ccm_ui::State;
use ccm_ui::state::Tab;
use rune::Runtime;

use crate::support::{click, cmd, cmd_shift, elements, escape, focused, runtime, runtime_on, type_text};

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
    let mut rt = runtime("idle");
    assert_eq!(panes(&rt), [Tab::Sessions]);
    for tab in [Tab::Bookmarks, Tab::Find, Tab::Open, Tab::Sessions] {
        click(&mut rt, tab.key());
        assert_eq!(panes(&rt), [tab]);
    }
    assert_eq!(focused(&rt), None, "tab buttons take no focus on a click, so shortcuts still reach the window");
}

#[test]
fn every_shortcut_switches_tabs_with_nothing_focused() {
    let mut rt = runtime("idle");
    for tab in [Tab::Open, Tab::Bookmarks, Tab::Sessions, Tab::Open] {
        assert_eq!(focused(&rt), None, "before {tab:?}");
        shortcut(&mut rt, tab);
        assert_eq!(panes(&rt), [tab]);
    }
    cmd_shift(&mut rt, 'f');
    assert_eq!(panes(&rt), [Tab::Find]);
    assert_eq!(focused(&rt).as_deref(), Some("find-field"), "⇧⌘F focuses the query");
}

#[test]
fn every_shortcut_switches_tabs_from_a_focused_field() {
    for tab in [Tab::Bookmarks, Tab::Find, Tab::Open] {
        let mut rt = runtime("idle");
        click(&mut rt, "session-filter");
        assert_eq!(focused(&rt).as_deref(), Some("session-filter"));
        shortcut(&mut rt, tab);
        assert_eq!(panes(&rt), [tab], "{tab:?} from the name box");
    }
    let mut rt = runtime("idle");
    cmd(&mut rt, '3');
    assert_eq!(focused(&rt).as_deref(), Some("find-field"), "⌘3 focuses the query too");
    cmd(&mut rt, '1');
    assert_eq!(panes(&rt), [Tab::Sessions], "⌘1 from the find field");
    click(&mut rt, "session-filter");
    cmd_shift(&mut rt, 'f');
    assert_eq!((panes(&rt), focused(&rt).as_deref()), (vec![Tab::Find], Some("find-field")));
}

#[test]
fn the_find_shortcut_takes_the_keys_typed_after_it() {
    let mut rt = runtime("idle");
    cmd_shift(&mut rt, 'f');
    type_text(&mut rt, "flaky");
    assert_eq!(rt.state.find.query.text, "flaky");
}

#[test]
fn a_pane_keeps_its_state_across_switches() {
    let mut rt = runtime("idle");
    click(&mut rt, "session-filter");
    type_text(&mut rt, "login");
    assert_eq!(elements(&rt).session_rows(), [SESSION_IDS[0]]);
    cmd(&mut rt, '2');
    cmd(&mut rt, '1');
    assert_eq!(rt.state.filters.text.text, "login");
    assert_eq!(elements(&rt).session_rows(), [SESSION_IDS[0]], "the list is still filtered");
}

#[test]
fn cmd_b_collapses_the_sidebar_and_brings_it_back_and_remembers_it() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    cmd(&mut rt, 'b');
    let tree = elements(&rt);
    assert!(!tree.has("sidebar") && !tree.has("sidebar-handle"));
    assert!(tree.has("sidebar-rail") && tree.has("sidebar-expand"), "a rail keeps the way back");
    let saved = |b: &FakeBackend| {
        b.sent().iter().rev().find_map(|c| if let Command::SaveSettings(c) = c { Some(c.ui.sidebar_collapsed) } else { None })
    };
    assert_eq!(saved(&backend), Some(true));
    assert!(rt.state.config().ui.sidebar_collapsed, "the save came back as the stored settings");
    click(&mut rt, "sidebar-expand");
    assert!(elements(&rt).has("sidebar"));
    assert_eq!(saved(&backend), Some(false));
    cmd(&mut rt, 'b');
    cmd(&mut rt, '4');
    assert_eq!(panes(&rt), [Tab::Open], "a tab shortcut brings a collapsed sidebar back");
    cmd(&mut rt, '1');
    click(&mut rt, "sidebar-collapse");
    assert!(!elements(&rt).has("sidebar"), "the button beside the name box hides it too");
    assert_eq!(saved(&backend), Some(true));
}

#[test]
fn cmd_comma_opens_settings_and_escape_closes_it_wherever_focus_was() {
    let mut rt = runtime("idle");
    cmd(&mut rt, ',');
    assert!(elements(&rt).has("settings"));
    escape(&mut rt);
    assert!(!elements(&rt).has("settings"));
    assert!(rt.state.overlays.layers().is_empty());

    click(&mut rt, "session-filter");
    cmd(&mut rt, ',');
    assert!(elements(&rt).has("settings"));
    escape(&mut rt);
    assert!(!elements(&rt).has("settings"), "Escape closes the dialog opened from a focused field");

    click(&mut rt, "open-settings");
    assert!(elements(&rt).has("settings"));
    cmd(&mut rt, '2');
    assert_eq!(panes(&rt), [Tab::Bookmarks], "the dialog's own preview routes shortcuts");
    click(&mut rt, "settings-close");
    assert!(!elements(&rt).has("settings"));
}

#[test]
fn escape_with_nothing_to_close_passes() {
    let mut rt = runtime("idle");
    let before = rt.state.esc_snapshot();
    escape(&mut rt);
    assert_eq!(rt.state.esc_snapshot(), before);
}

#[test]
fn escape_clears_the_multi_selection_before_it_stops_a_turn() {
    let backend = Arc::new(FakeBackend::scenario("busy").unwrap_or_else(|| panic!("busy")));
    let mut rt = runtime_on(Arc::clone(&backend));
    click(&mut rt, &format!("session:{}", SESSION_IDS[0]));
    rt.update(|s, _| {
        let id = s.rows()[1].id.clone();
        s.toggle_selected(&id);
    });
    escape(&mut rt);
    assert!(rt.state.selection().is_empty());
    let stops = |b: &FakeBackend| {
        b.sent().iter().filter(|c| matches!(c, Command::Chat { command: ccm_domain::backend::ChatCommand::Stop, .. })).count()
    };
    assert_eq!(stops(&backend), 0, "the selection took that Escape");
    escape(&mut rt);
    assert_eq!(stops(&backend), 1, "the next stops the running turn");
}

#[test]
fn cmd_period_stops_the_running_turn_and_nothing_once_idle() {
    let backend = Arc::new(FakeBackend::scenario("busy").unwrap_or_else(|| panic!("busy")));
    let mut rt = runtime_on(Arc::clone(&backend));
    let stops = |b: &FakeBackend| {
        b.sent().iter().filter(|c| matches!(c, Command::Chat { command: ccm_domain::backend::ChatCommand::Stop, .. })).count()
    };
    cmd(&mut rt, '.');
    assert_eq!(stops(&backend), 0, "no session open, nothing to stop");
    click(&mut rt, &format!("session:{}", SESSION_IDS[0]));
    cmd(&mut rt, '.');
    assert_eq!(stops(&backend), 1);
    click(&mut rt, &format!("session:{}", SESSION_IDS[1]));
    cmd(&mut rt, '.');
    assert_eq!(stops(&backend), 1, "an idle session has no turn to stop");
}

#[test]
fn escape_in_a_sidebar_field_never_stops_the_open_sessions_turn() {
    let backend = Arc::new(FakeBackend::scenario("busy").unwrap_or_else(|| panic!("busy")));
    let mut rt = runtime_on(Arc::clone(&backend));
    click(&mut rt, &format!("session:{}", SESSION_IDS[0]));
    let stops = |backend: &FakeBackend| {
        backend.sent().into_iter().filter(|c| matches!(c, Command::Chat { command: ChatCommand::Stop, .. })).count()
    };
    click(&mut rt, "session-filter");
    type_text(&mut rt, "flaky");
    escape(&mut rt);
    cmd(&mut rt, '3');
    type_text(&mut rt, "tag:");
    escape(&mut rt);
    escape(&mut rt);
    assert_eq!(stops(&backend), 0, "Escape leaving the filter or the find field leaves the turn running");
    rt.update(|_, tx| tx.blur());
    rt.frame(0.0);
    escape(&mut rt);
    assert_eq!(stops(&backend), 1, "with nothing focused it stops the turn, as the chat pane does");
}
