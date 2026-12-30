//! Where keyboard focus goes as the find bar closes: back to what had it as ⌘F opened the bar, or to nothing, so keys
//! reach the window's router again; never to a control near the field, least of all a turn's hover ⋯, which takes no
//! keyboard focus while hidden.

use ccm_ui::WindowShell;
use ccm_ui::views::transcript::find_bar::FIELD;
use rune::{Key, Mods, Runtime};

use super::find::{alphas, window};
use crate::support::{click, cmd, escape, focused, press, settle};

fn enter(rt: &mut Runtime<WindowShell>) {
    press(rt, Key::Enter, Mods::default());
    settle(rt);
}

/// Tab from nothing focused, round the window's stops until one comes back: each focused key in order.
fn tab_stops(rt: &mut Runtime<WindowShell>) -> Vec<String> {
    let mut seen = Vec::new();
    for _ in 0..200 {
        press(rt, Key::Tab, Mods::default());
        let Some(key) = focused(rt) else { break };
        if seen.contains(&key) {
            break;
        }
        seen.push(key);
    }
    seen
}

#[test]
fn closing_the_bar_leaves_nothing_focused_so_enter_opens_no_menu_and_presses_nothing() {
    for close in ["escape", "find-bar-close"] {
        let mut app = window(alphas());
        let rt = &mut app.rt;
        cmd(rt, 'f');
        assert_eq!(focused(rt).as_deref(), Some(FIELD));
        if close == "escape" {
            escape(rt);
        } else {
            click(rt, close);
        }
        settle(rt);
        assert!(!rt.state.session().find_bar.is_open());
        assert_eq!(focused(rt), None, "{close}: focus goes back to nothing, as before ⌘F");
        let version = rt.state.session().transcript_view().version();
        enter(rt);
        assert!(rt.state.session().turn_menu().is_none(), "{close}: Enter opens no turn menu");
        assert_eq!(rt.state.session().transcript_view().version(), version, "{close}: Enter presses nothing in the transcript");
    }
}

#[test]
fn closing_the_bar_hands_focus_back_to_the_control_that_had_it() {
    let mut app = window(alphas());
    let rt = &mut app.rt;
    press(rt, Key::Tab, Mods::default());
    let Some(before) = focused(rt) else { panic!("Tab focuses nothing") };
    cmd(rt, 'f');
    assert_eq!(focused(rt).as_deref(), Some(FIELD));
    escape(rt);
    settle(rt);
    assert_eq!(focused(rt), Some(before));
}

#[test]
fn tab_never_lands_on_a_turns_hidden_actions() {
    let mut app = window(alphas());
    let rt = &mut app.rt;
    let stops = tab_stops(rt);
    assert!(!stops.is_empty(), "the window has Tab stops");
    let hidden: Vec<&String> = stops.iter().filter(|k| k.starts_with("turn-more:") || *k == "copy-id").collect();
    assert!(hidden.is_empty(), "Tab reached hidden actions: {hidden:?} in {stops:?}");
}
