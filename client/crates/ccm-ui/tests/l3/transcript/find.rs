//! The in-session find bar through Rune's real input: ⌘F opens it on its field, typing searches once the typing
//! pauses, Enter and ⌘G step forward and ⇧Enter and ⌘⇧G back with wrap, the toggles and the match-number field, an
//! invalid regex, ↗ to the Find tab, and focus staying in the field through every press so Escape still closes it.

use ccm_domain::backend::transcript::{Block, ToolResult, Turn, TurnKind};
use ccm_ui::State;
use ccm_ui::views::transcript::find_bar::FIELD;
use rune::{Key, Mods, Runtime};

use super::{first_idle, idle_with, opened, reply, turn, user};
use crate::support::{click, cmd, cmd_shift, escape, focused, press, settle, type_text};

/// Past the typing pause.
const PAUSE: f64 = 0.3;

/// A session whose prompts, replies and one Bash call hold "alpha" in known places.
pub fn alphas() -> Vec<Turn> {
    let bash = Block::ToolCall {
        id: "t1".into(),
        name: "Bash".into(),
        input_json: r#"{"command":"ls"}"#.into(),
        summary: "ls".into(),
        result: Some(ToolResult::text("t1", "alpha.txt\nbeta.txt", false)),
    };
    vec![
        user("u1", "Find alpha here."),
        reply("a1", "An **alpha** in bold, then plain alpha."),
        user("u2", "No match in this one."),
        turn("a2", TurnKind::Assistant { model: None, effort: None, blocks: vec![bash, Block::Text { text: "Listed.".into() }] }),
        user("u3", "Last alpha."),
    ]
}

pub fn window(turns: Vec<Turn>) -> Runtime<State> {
    opened(idle_with(turns), first_idle(), ccm_ui::tokens::WINDOW).1
}

/// Opens the bar and types `query`, then lets the typing pause pass.
pub fn find(rt: &mut Runtime<State>, query: &str) {
    cmd(rt, 'f');
    type_text(rt, query);
    pause(rt);
}

pub fn pause(rt: &mut Runtime<State>) {
    rt.frame(PAUSE);
    settle(rt);
}

/// The active match (1-based) and the count.
pub fn count(rt: &Runtime<State>) -> (usize, usize) {
    let s = rt.state.transcript_view().search();
    (s.active().map_or(0, |a| a + 1), s.hits().len())
}

/// Each painted match: the element path of the text it is on and the words it covers.
pub fn marks(rt: &Runtime<State>) -> Vec<(String, String)> {
    rt.elements().into_iter().filter(|e| e.role == "mark" && !e.exiting).map(|e| (e.path, e.text.unwrap_or_default())).collect()
}

/// The active match's highlight.
pub fn active_mark(rt: &Runtime<State>) -> Option<(String, String)> {
    rt.elements()
        .into_iter()
        .find(|e| e.role == "mark" && e.key.as_deref() == Some("find-active"))
        .map(|e| (e.path, e.text.unwrap_or_default()))
}

fn enter(rt: &mut Runtime<State>, shift: bool) {
    press(rt, Key::Enter, Mods { shift, ..Mods::default() });
    settle(rt);
}

#[test]
fn command_f_opens_the_bar_on_its_field_and_typing_searches_once_it_pauses() {
    let mut rt = window(alphas());
    cmd(&mut rt, 'f');
    assert!(rt.state.find_bar.is_open());
    assert_eq!(focused(&rt).as_deref(), Some(FIELD));
    type_text(&mut rt, "alpha");
    rt.frame(0.1);
    assert_eq!(count(&rt), (0, 0), "nothing yet: the typing has not paused");
    pause(&mut rt);
    assert_eq!(count(&rt), (1, 4), "both prompts' and the reply's two; the Bash result needs the tools toggle");
    enter(&mut rt, false);
    assert_eq!(count(&rt).0, 2);
    enter(&mut rt, false);
    enter(&mut rt, false);
    assert_eq!(count(&rt).0, 4);
    enter(&mut rt, false);
    assert_eq!(count(&rt).0, 1, "next from the last wraps to the first");
    enter(&mut rt, true);
    assert_eq!(count(&rt).0, 4, "previous from the first wraps to the last");
    cmd(&mut rt, 'g');
    assert_eq!(count(&rt).0, 1, "⌘G steps on");
    cmd_shift(&mut rt, 'g');
    assert_eq!(count(&rt).0, 4, "⌘⇧G steps back");
    assert_eq!(focused(&rt).as_deref(), Some(FIELD));
    escape(&mut rt);
    assert!(!rt.state.find_bar.is_open(), "Escape in the field closes the bar");
    assert!(marks(&rt).is_empty(), "and its highlights go");
    cmd(&mut rt, 'f');
    assert_eq!(rt.state.find_bar.query.text, "alpha", "the query stays for next time");
    assert_eq!(count(&rt), (1, 4));
}

#[test]
fn enter_before_the_pause_searches_instead_of_stepping() {
    let mut rt = window(alphas());
    cmd(&mut rt, 'f');
    type_text(&mut rt, "alpha");
    enter(&mut rt, false);
    assert_eq!(count(&rt), (1, 4));
}

#[test]
fn every_bar_button_leaves_focus_in_the_field_so_escape_still_closes_the_bar() {
    for key in ["find-bar-case", "find-bar-word", "find-bar-regex", "find-bar-tools", "find-bar-prev", "find-bar-next"] {
        let mut rt = window(alphas());
        find(&mut rt, "alpha");
        click(&mut rt, key);
        settle(&mut rt);
        assert_eq!(focused(&rt).as_deref(), Some(FIELD), "{key} took focus");
        escape(&mut rt);
        assert!(!rt.state.find_bar.is_open(), "Escape after {key} closes the bar");
    }
}

#[test]
fn the_arrow_buttons_step_with_wrap_and_the_cross_closes_the_bar() {
    let mut rt = window(alphas());
    find(&mut rt, "alpha");
    click(&mut rt, "find-bar-prev");
    assert_eq!(count(&rt), (4, 4), "‹ from the first wraps to the last");
    click(&mut rt, "find-bar-next");
    assert_eq!(count(&rt).0, 1, "› from the last wraps to the first");
    click(&mut rt, "find-bar-next");
    assert_eq!(count(&rt).0, 2);
    click(&mut rt, "find-bar-prev");
    assert_eq!(count(&rt).0, 1);
    click(&mut rt, "find-bar-close");
    settle(&mut rt);
    assert!(!rt.state.find_bar.is_open(), "✕ closes the bar");
    assert!(marks(&rt).is_empty(), "and its highlights go");
    let keys: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.key).collect();
    assert!(!keys.iter().any(|k| k == "find-bar" || k == "find-ruler"), "the bar and its ruler go");
}

#[test]
fn hovering_an_off_toggle_lifts_its_icon_to_the_text_colour() {
    let mut rt = window(alphas());
    find(&mut rt, "alpha");
    let icon = |rt: &Runtime<State>| {
        rt.elements().into_iter().find(|e| e.path.contains("/find-bar-word/") && !e.exiting).and_then(|e| e.text_color)
    };
    let p = ccm_ui::tokens::palette(true);
    assert_eq!(icon(&rt), Some(p.muted));
    let [x, y, w, h] = crate::support::rect(&rt, "find-bar-word");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    settle(&mut rt);
    assert_eq!(icon(&rt), Some(p.text));
}

#[test]
fn a_regex_matches_by_pattern() {
    let mut rt = window(alphas());
    find(&mut rt, "al.ha");
    assert_eq!(count(&rt), (0, 0), "literal by default");
    click(&mut rt, "find-bar-regex");
    assert_eq!(count(&rt), (1, 4), "the pattern finds every alpha");
    let painted: Vec<String> = marks(&rt).into_iter().map(|(_, w)| w).collect();
    assert!(!painted.is_empty() && painted.iter().all(|w| w == "alpha"), "{painted:?}");
}

#[test]
fn the_toggles_search_again_from_the_first_match() {
    let mut rt = window(alphas());
    find(&mut rt, "Alpha");
    assert_eq!(count(&rt), (1, 4), "case folds by default");
    click(&mut rt, "find-bar-case");
    assert!(rt.state.find_bar.opts.case_sensitive);
    assert_eq!(count(&rt), (0, 0), "no capital Alpha anywhere");
    click(&mut rt, "find-bar-case");
    cmd(&mut rt, 'g');
    click(&mut rt, "find-bar-tools");
    assert_eq!(count(&rt), (1, 5), "the tools toggle adds the Bash result and starts over");
    click(&mut rt, "find-bar-word");
    assert_eq!(count(&rt).1, 5, "whole word: `alpha.txt`'s alpha is a word too");
    let mut rt = window(vec![user("u1", "alphas and alpha")]);
    find(&mut rt, "alpha");
    click(&mut rt, "find-bar-word");
    assert_eq!(count(&rt), (1, 1));
}

#[test]
fn an_invalid_regex_says_so_and_steps_nowhere() {
    let mut rt = window(alphas());
    find(&mut rt, "al(pha");
    assert_eq!(count(&rt), (0, 0), "literal: no such text");
    click(&mut rt, "find-bar-regex");
    let tree = crate::support::elements(&rt);
    assert_eq!(tree.text("find-bar-error"), Some("Invalid regex"));
    let why = tree.label("find-bar-error").unwrap_or_default().to_owned();
    assert!(!why.is_empty() && why != "Invalid regex", "the engine's reason is its label: {why:?}");
    let error = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("find-bar-error")).and_then(|e| e.text_color);
    assert_eq!(error, Some(ccm_ui::tokens::palette(true).danger));
    cmd(&mut rt, 'g');
    assert_eq!(count(&rt), (0, 0));
    assert!(marks(&rt).is_empty());
    let next = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("find-bar-next")).map(|e| e.opacity);
    assert_eq!(next, Some(ccm_ui::tokens::opacity::DISABLED), "‹ and › are dim with no match");
}

#[test]
fn the_match_number_field_goes_to_the_number_typed_and_back_to_the_query() {
    let mut rt = window(alphas());
    find(&mut rt, "alpha");
    click(&mut rt, "find-bar-index");
    assert_eq!(focused(&rt).as_deref(), Some("find-bar-index"));
    assert!(rt.state.find_bar.index.text.is_empty(), "it takes focus empty, the active number its placeholder");
    type_text(&mut rt, "3x");
    enter(&mut rt, false);
    assert_eq!(count(&rt), (3, 4), "digits only, then Enter goes there");
    assert_eq!(focused(&rt).as_deref(), Some(FIELD), "and focus is back in the query");
    click(&mut rt, "find-bar-index");
    type_text(&mut rt, "999");
    enter(&mut rt, false);
    assert_eq!(count(&rt), (4, 4), "a number past the last clamps to it");
    click(&mut rt, "find-bar-index");
    type_text(&mut rt, "2");
    escape(&mut rt);
    assert_eq!(count(&rt), (4, 4), "Escape drops the draft");
    assert!(rt.state.find_bar.is_open(), "and keeps the bar open");
}

#[test]
fn the_globe_hands_the_query_to_the_find_tab_pinned_to_this_session() {
    let mut rt = window(alphas());
    find(&mut rt, "alpha");
    click(&mut rt, "find-bar-everywhere");
    settle(&mut rt);
    assert_eq!(rt.state.sidebar.tab, ccm_ui::state::Tab::Find);
    assert_eq!(rt.state.find.query.text, format!("session:{} alpha", first_idle()));
    assert_eq!(focused(&rt).as_deref(), Some("find-field"), "the Find tab's field has focus");
    assert!(rt.state.find.submitted().is_none(), "nothing is run yet");
}

#[test]
fn a_one_line_selection_in_the_transcript_seeds_the_query_and_searches_at_once() {
    let mut rt = window(alphas());
    let Some([x, y, w, h]) = rt.elements().into_iter().find(|e| e.text.as_deref() == Some("Last alpha.")).map(|e| e.rect) else {
        panic!("no prompt says it")
    };
    let (from, to) = ((x + 1.0, y + h / 2.0), (x + w / 2.0, y + h / 2.0));
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    rt.frame(super::FRAME);
    rt.pointer_move(to.0, to.1);
    rt.frame(super::FRAME);
    rt.pointer_up(to.0, to.1);
    rt.frame(super::FRAME);
    let picked = rt.selected_text().unwrap_or_default();
    assert!(picked.starts_with("Last") && !picked.contains('\n'), "{picked:?}");
    cmd(&mut rt, 'f');
    assert_eq!(rt.state.find_bar.query.text, picked.trim(), "the selection");
    assert_eq!(count(&rt), (1, 1), "searched without waiting for a pause");
}
