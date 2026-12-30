//! Find in a diff: `DiffView` paints no ranges in its lines, so the active match's line is selected (and no other
//! diff's) and lands in its box; a match in a diff's file heading is painted on it. On `claude-edit-diff`, whose two
//! Edits rename `add` to `sum_two` in `calc.py`.

use ccm_ui::WindowShell;
use rune::Runtime;
use rune_kit::diff::LineRange;

use super::find::{active_mark, count, marks, pause, window};
use crate::support::{click, cmd, settle, type_text};

/// The bar open with the tools toggle on, searching `q`.
fn find_in_tools(rt: &mut Runtime<WindowShell>, q: &str) {
    cmd(rt, 'f');
    click(rt, "find-bar-tools");
    type_text(rt, q);
    pause(rt);
}

#[test]
fn a_match_on_a_diff_line_selects_it() {
    let mut app = window("claude-edit-diff");
    let rt = &mut app.rt;
    find_in_tools(rt, "def sum_two");
    assert!(count(rt).1 >= 1);
    let Some(found) = rt.state.session().transcript_view().found_line() else { panic!("the match is on a diff line") };
    assert_eq!(
        rt.state.session().transcript_view().diff(&found.key).selection(),
        Some(LineRange::line(0, found.line)),
        "the line is selected"
    );
    rt.update(|s, _| s.session_mut().set_mode("everything"));
    settle(rt);
    assert!(rt.state.session().transcript_view().found_line().is_some(), "drawn whole, the line is still the match");
}

#[test]
fn a_match_in_a_diffs_heading_is_painted_and_selects_no_line() {
    let mut app = window("claude-edit-diff");
    let rt = &mut app.rt;
    find_in_tools(rt, "calc.py");
    let (_, n) = count(rt);
    for _ in 0..n {
        if active_mark(rt).is_some_and(|(p, _)| p.contains("heading")) {
            assert_eq!(rt.state.session().transcript_view().found_line(), None, "a heading is no line");
            return;
        }
        cmd(rt, 'g');
        settle(rt);
    }
    panic!("no match lands on a diff's heading: {:?}", marks(rt));
}
