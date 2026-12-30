//! The in-session find bar through Rune's real input: ⌘F opens it on its field, typing searches once the typing
//! pauses, Enter and ⌘G step forward and ⇧Enter and ⌘⇧G back with wrap, the toggles and the match-number field, an
//! invalid regex, ↗ to the Find tab, and focus staying in the field through every press so Escape still closes it.

use ccm_ui::WindowShell;
use ccm_ui::views::transcript::find_bar::FIELD;
use rune::{Key, Mods, Runtime};

use super::opened;
use crate::support::{Seed, TestApp, click, cmd, cmd_shift, escape, focused, press, settle, type_text};

/// Past the typing pause.
const PAUSE: f64 = 0.3;

/// A captured session whose prompts, replies and one Bash call hold "alpha" in known places: the first prompt three
/// times (it asks for the reply word for word), its reply twice, the third prompt once, and the Bash call's `ls` output
/// once (`alpha.txt`).
pub fn alphas() -> &'static str {
    "shapes/alphas"
}

/// The matches outside tool calls.
pub const ALPHAS: usize = 6;

/// Fixture `name` open in a window.
pub fn window(name: &str) -> TestApp {
    opened(Seed::new(), name)
}

/// Opens the bar and types `query`, then lets the typing pause pass.
pub fn find(rt: &mut Runtime<WindowShell>, query: &str) {
    cmd(rt, 'f');
    type_text(rt, query);
    pause(rt);
}

pub fn pause(rt: &mut Runtime<WindowShell>) {
    rt.frame(PAUSE);
    settle(rt);
}

/// The active match (1-based) and the count.
pub fn count(rt: &Runtime<WindowShell>) -> (usize, usize) {
    let s = rt.state.session().transcript_view().search();
    (s.active().map_or(0, |a| a + 1), s.hits().len())
}

/// Each painted match: the element path of the text it is on and the words it covers.
pub fn marks(rt: &Runtime<WindowShell>) -> Vec<(String, String)> {
    rt.elements().into_iter().filter(|e| e.role == "mark" && !e.exiting).map(|e| (e.path, e.text.unwrap_or_default())).collect()
}

/// The active match's highlight.
pub fn active_mark(rt: &Runtime<WindowShell>) -> Option<(String, String)> {
    rt.elements()
        .into_iter()
        .find(|e| e.role == "mark" && e.key.as_deref() == Some("find-active"))
        .map(|e| (e.path, e.text.unwrap_or_default()))
}

fn enter(rt: &mut Runtime<WindowShell>, shift: bool) {
    press(rt, Key::Enter, Mods { shift, ..Mods::default() });
    settle(rt);
}

#[test]
fn command_f_opens_the_bar_on_its_field_and_typing_searches_once_it_pauses() {
    let mut app = window(alphas());
    let rt = &mut app.rt;
    cmd(rt, 'f');
    assert!(rt.state.session().find_bar.is_open());
    assert_eq!(focused(rt).as_deref(), Some(FIELD));
    type_text(rt, "alpha");
    rt.frame(0.1);
    assert_eq!(count(rt), (0, 0), "nothing yet: the typing has not paused");
    pause(rt);
    assert_eq!(count(rt), (1, ALPHAS), "the prompts' and the reply's; the Bash result needs the tools toggle");
    enter(rt, false);
    assert_eq!(count(rt).0, 2);
    for _ in 2..ALPHAS {
        enter(rt, false);
    }
    assert_eq!(count(rt).0, ALPHAS);
    enter(rt, false);
    assert_eq!(count(rt).0, 1, "next from the last wraps to the first");
    enter(rt, true);
    assert_eq!(count(rt).0, ALPHAS, "previous from the first wraps to the last");
    cmd(rt, 'g');
    assert_eq!(count(rt).0, 1, "⌘G steps on");
    cmd_shift(rt, 'g');
    assert_eq!(count(rt).0, ALPHAS, "⌘⇧G steps back");
    assert_eq!(focused(rt).as_deref(), Some(FIELD));
    escape(rt);
    assert!(!rt.state.session().find_bar.is_open(), "Escape in the field closes the bar");
    assert!(marks(rt).is_empty(), "and its highlights go");
    cmd(rt, 'f');
    assert_eq!(rt.state.session().find_bar.query.text, "alpha", "the query stays for next time");
    assert_eq!(count(rt), (1, ALPHAS));
}

#[test]
fn enter_before_the_pause_searches_instead_of_stepping() {
    let mut app = window(alphas());
    let rt = &mut app.rt;
    cmd(rt, 'f');
    type_text(rt, "alpha");
    enter(rt, false);
    assert_eq!(count(rt), (1, ALPHAS));
}

#[test]
fn every_bar_button_leaves_focus_in_the_field_so_escape_still_closes_the_bar() {
    for key in ["find-bar-case", "find-bar-word", "find-bar-regex", "find-bar-tools", "find-bar-prev", "find-bar-next"] {
        let mut app = window(alphas());
        let rt = &mut app.rt;
        find(rt, "alpha");
        click(rt, key);
        settle(rt);
        assert_eq!(focused(rt).as_deref(), Some(FIELD), "{key} took focus");
        escape(rt);
        assert!(!rt.state.session().find_bar.is_open(), "Escape after {key} closes the bar");
    }
}

#[test]
fn the_arrow_buttons_step_with_wrap_and_the_cross_closes_the_bar() {
    let mut app = window(alphas());
    let rt = &mut app.rt;
    find(rt, "alpha");
    click(rt, "find-bar-prev");
    assert_eq!(count(rt), (ALPHAS, ALPHAS), "‹ from the first wraps to the last");
    click(rt, "find-bar-next");
    assert_eq!(count(rt).0, 1, "› from the last wraps to the first");
    click(rt, "find-bar-next");
    assert_eq!(count(rt).0, 2);
    click(rt, "find-bar-prev");
    assert_eq!(count(rt).0, 1);
    click(rt, "find-bar-close");
    settle(rt);
    assert!(!rt.state.session().find_bar.is_open(), "✕ closes the bar");
    assert!(marks(rt).is_empty(), "and its highlights go");
    let keys: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.key).collect();
    assert!(!keys.iter().any(|k| k == "find-bar" || k == "find-ruler"), "the bar and its ruler go");
}

#[test]
fn hovering_an_off_toggle_lifts_its_icon_to_the_text_colour() {
    let mut app = window(alphas());
    let rt = &mut app.rt;
    find(rt, "alpha");
    let icon = |rt: &Runtime<WindowShell>| {
        rt.elements().into_iter().find(|e| e.path.contains("/find-bar-word/") && !e.exiting).and_then(|e| e.text_color)
    };
    let p = ccm_ui::tokens::palette(true);
    assert_eq!(icon(rt), Some(p.muted));
    let [x, y, w, h] = crate::support::rect(rt, "find-bar-word");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    settle(rt);
    assert_eq!(icon(rt), Some(p.text));
}

#[test]
fn a_regex_matches_by_pattern() {
    let mut app = window(alphas());
    let rt = &mut app.rt;
    find(rt, "al.ha");
    assert_eq!(count(rt), (0, 0), "literal by default");
    click(rt, "find-bar-regex");
    assert_eq!(count(rt), (1, ALPHAS), "the pattern finds every alpha");
    let painted: Vec<String> = marks(rt).into_iter().map(|(_, w)| w).collect();
    assert!(!painted.is_empty() && painted.iter().all(|w| w == "alpha"), "{painted:?}");
}

#[test]
fn the_toggles_search_again_from_the_first_match() {
    let mut app = window(alphas());
    let rt = &mut app.rt;
    find(rt, "Alpha");
    assert_eq!(count(rt), (1, ALPHAS), "case folds by default");
    click(rt, "find-bar-case");
    assert!(rt.state.session().find_bar.opts.case_sensitive);
    assert_eq!(count(rt), (0, 0), "no capital Alpha anywhere");
    click(rt, "find-bar-case");
    cmd(rt, 'g');
    click(rt, "find-bar-tools");
    assert_eq!(count(rt), (1, ALPHAS + 1), "the tools toggle adds the Bash result and starts over");
    click(rt, "find-bar-word");
    assert_eq!(count(rt).1, ALPHAS + 1, "whole word: `alpha.txt`'s alpha is a word too");
}

#[test]
fn an_invalid_regex_says_so_and_steps_nowhere() {
    let mut app = window(alphas());
    let rt = &mut app.rt;
    find(rt, "al(pha");
    assert_eq!(count(rt), (0, 0), "literal: no such text");
    click(rt, "find-bar-regex");
    let tree = crate::support::elements(rt);
    assert_eq!(tree.text("find-bar-error"), Some("Invalid regex"));
    let why = tree.label("find-bar-error").unwrap_or_default().to_owned();
    assert!(!why.is_empty() && why != "Invalid regex", "the engine's reason is its label: {why:?}");
    let error = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("find-bar-error")).and_then(|e| e.text_color);
    assert_eq!(error, Some(ccm_ui::tokens::palette(true).danger));
    cmd(rt, 'g');
    assert_eq!(count(rt), (0, 0));
    assert!(marks(rt).is_empty());
    let next = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("find-bar-next")).map(|e| e.opacity);
    assert_eq!(next, Some(ccm_ui::tokens::opacity::DISABLED), "‹ and › are dim with no match");
}

#[test]
fn the_match_number_field_goes_to_the_number_typed_and_back_to_the_query() {
    let mut app = window(alphas());
    let rt = &mut app.rt;
    find(rt, "alpha");
    click(rt, "find-bar-index");
    assert_eq!(focused(rt).as_deref(), Some("find-bar-index"));
    assert!(rt.state.session().find_bar.index.text.is_empty(), "it takes focus empty, the active number its placeholder");
    type_text(rt, "3x");
    enter(rt, false);
    assert_eq!(count(rt), (3, ALPHAS), "digits only, then Enter goes there");
    assert_eq!(focused(rt).as_deref(), Some(FIELD), "and focus is back in the query");
    click(rt, "find-bar-index");
    type_text(rt, "999");
    enter(rt, false);
    assert_eq!(count(rt), (ALPHAS, ALPHAS), "a number past the last clamps to it");
    click(rt, "find-bar-index");
    type_text(rt, "2");
    escape(rt);
    assert_eq!(count(rt), (ALPHAS, ALPHAS), "Escape drops the draft");
    assert!(rt.state.session().find_bar.is_open(), "and keeps the bar open");
}

#[test]
fn the_globe_hands_the_query_to_the_find_tab_pinned_to_this_session() {
    let mut app = window(alphas());
    let id = app.id(alphas()).to_owned();
    let rt = &mut app.rt;
    find(rt, "alpha");
    click(rt, "find-bar-everywhere");
    settle(rt);
    assert_eq!(rt.state.session().sidebar.tab, ccm_ui::state::Tab::Find);
    assert_eq!(rt.state.session().find.query.text, format!("session:{id} alpha"));
    assert_eq!(focused(rt).as_deref(), Some("find-field"), "the Find tab's field has focus");
    assert!(rt.state.session().find.submitted().is_none(), "nothing is run yet");
}

#[test]
fn a_one_line_selection_in_the_transcript_seeds_the_query_and_searches_at_once() {
    let mut app = window(alphas());
    let rt = &mut app.rt;
    let says = |e: &rune::ElementInfo| {
        !e.exiting && e.path.contains("/bubble/") && e.visible[3] > 0.0 && e.text.as_deref().is_some_and(|t| t.starts_with("Last alpha."))
    };
    let found = rt.elements().into_iter().find(says).map(|e| e.visible);
    let Some([x, y, w, _]) = found else { panic!("no prompt says it") };
    // Along its first line, which the prompt wraps under.
    let line = y + 8.0;
    let (from, to) = ((x + 1.0, line), (x + w / 2.0, line));
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    rt.frame(super::FRAME);
    rt.pointer_move(to.0, to.1);
    rt.frame(super::FRAME);
    rt.pointer_up(to.0, to.1);
    rt.frame(super::FRAME);
    let picked = rt.selected_text().unwrap_or_default();
    assert!(picked.starts_with("Last") && !picked.contains('\n'), "{picked:?}");
    cmd(rt, 'f');
    assert_eq!(rt.state.session().find_bar.query.text, picked.trim(), "the selection");
    assert_eq!(count(rt), (1, 1), "searched without waiting for a pause");
}
