//! Tool cards in the window over captured sessions: a header opens and closes every part, a closed part's row opens it,
//! a clamp lifts, each mode sizes a card's bodies, and a diff's box is a definite height its diff view fills. Each test
//! opens the session holding the call it needs (`claude-tool-cards`, `claude-edit-diff`, `claude-subagent-badges`,
//! `torture-formatting`) and scrolls to it. The card kinds no captured session holds (images, a question's answers,
//! notebook edits, Agy's checklist) are drawn from their blocks in `ccm-ui/src/transcript/cards/tests`.

use ccm_domain::backend::transcript::{Block, TurnKind};
use ccm_ui::WindowShell;
use rune::{ElementInfo, Runtime};

use super::opened;
use crate::support::{Seed, TestApp, press_labelled, settle};

/// Fixture `name` open in mode `mode`, scrolled to the first reply calling `tool` with input holding `needle`.
fn at_call(name: &str, tool: &str, needle: &str, mode: &str) -> TestApp {
    let mut app = opened(Seed::new(), name);
    app.rt.update(|s, _| s.session_mut().set_mode(mode));
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    let tv = app.rt.state.session().transcript_view();
    let calls = |kind: &TurnKind| match kind {
        TurnKind::Assistant { blocks, .. } => {
            blocks.iter().any(|b| matches!(b, Block::ToolCall { name, input_json, .. } if name == tool && input_json.contains(needle)))
        }
        _ => false,
    };
    let row = tv.rows().iter().find(|r| calls(&tv.turns()[r.turn].kind)).map(|r| r.key.clone());
    let Some(row) = row else { panic!("no {tool} call holding {needle:?} in {name}") };
    app.rt.update(move |_, tx| tx.scroll_key_to(row.clone(), ccm_ui::tokens::transcript::JUMP_TOP));
    settle(&mut app.rt);
    app
}

/// `claude-tool-cards`' `wc` call.
fn wc(mode: &str) -> TestApp {
    at_call("claude-tool-cards", "Bash", "wc", mode)
}

/// `torture-formatting`'s three-thousand-line `seq`.
fn seq(mode: &str) -> TestApp {
    at_call("torture-formatting", "Bash", "seq 1 3000", mode)
}

fn live(rt: &Runtime<WindowShell>) -> Vec<ElementInfo> {
    rt.elements().into_iter().filter(|e| !e.exiting && e.visible[3] > 0.0).collect()
}

fn keyed(rt: &Runtime<WindowShell>, key: &str) -> Option<ElementInfo> {
    live(rt).into_iter().find(|e| e.key.as_deref() == Some(key))
}

fn labelled(rt: &Runtime<WindowShell>, label: &str) -> Option<ElementInfo> {
    live(rt).into_iter().find(|e| e.label.as_deref() == Some(label))
}

fn has_key_starting(rt: &Runtime<WindowShell>, prefix: &str) -> bool {
    live(rt).iter().any(|e| e.key.as_deref().is_some_and(|k| k.starts_with(prefix)))
}

fn text_of(rt: &Runtime<WindowShell>, key: &str) -> String {
    keyed(rt, key).and_then(|e| e.text).unwrap_or_else(|| panic!("no text keyed {key:?}"))
}

#[test]
fn a_cards_header_opens_every_part_and_closes_them_again() {
    let mut app = wc("default");
    let rt = &mut app.rt;
    assert!(keyed(rt, "script").is_none(), "Default draws the card closed");
    press_labelled(rt, "Show the Bash call");
    assert!(!text_of(rt, "script").is_empty(), "the command opens");
    assert!(!text_of(rt, "result").is_empty(), "the output opens with the input");
    press_labelled(rt, "Hide the Bash call");
    assert!(keyed(rt, "script").is_none() && keyed(rt, "result").is_none());
}

#[test]
fn a_card_opens_and_closes_in_the_frame_that_commits_it() {
    let mut app = wc("default");
    let rt = &mut app.rt;
    for label in ["Show the Bash call", "Hide the Bash call"] {
        let Some(e) = labelled(rt, label) else { panic!("nothing labelled {label:?}") };
        let (x, y) = (e.visible[0] + e.visible[2] / 2.0, e.visible[1] + e.visible[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(rt.double_click_interval + 0.01);
        crate::motion::still(rt, label);
    }
}

#[test]
fn a_closed_part_says_what_it_holds_and_opens_on_a_press() {
    let mut app = seq("inputs");
    let rt = &mut app.rt;
    assert!(keyed(rt, "script").is_some(), "Inputs opens the input");
    assert!(keyed(rt, "result").is_none());
    press_labelled(rt, "Show the output · 3000 lines");
    assert!(text_of(rt, "result").lines().any(|l| l == "2999"), "the whole output opens");
    let app = at_call("claude-edit-diff", "Edit", "sum_two", "inputs");
    assert!(has_key_starting(&app.rt, "diff:"), "Inputs opens diffs, so the changed lines draw");
}

#[test]
fn a_clamp_shows_its_first_lines_fading_out_and_lifts_to_all_of_them() {
    let mut app = seq("truncated");
    let rt = &mut app.rt;
    assert_eq!(text_of(rt, "result").lines().count(), 15, "Truncated shows fifteen lines of the output");
    assert!(keyed(rt, "fade").is_some(), "the cut fades out");
    press_labelled(rt, "show all 3000 lines");
    assert_eq!(text_of(rt, "result").lines().count(), 3_000);
    assert!(keyed(rt, "fade").is_none());
    let toggle = rt.elements().into_iter().any(|e| !e.exiting && e.label.as_deref() == Some("show less"));
    assert!(toggle, "the lifted body offers to clamp again under its last line");
}

/// The box an open part draws in: a scroll box's viewport, a clamp's column or the body's own box.
fn part_h(rt: &Runtime<WindowShell>, key: &str) -> f32 {
    keyed(rt, key).map_or_else(|| panic!("no {key:?}"), |e| e.rect[3])
}

#[test]
fn each_mode_sizes_a_cards_bodies_in_its_box_its_clamp_or_whole() {
    let line_h = ccm_ui::tokens::theme(&Default::default(), true).font.t.mono_body.line_height;
    let mut app = seq("default");
    press_labelled(&mut app.rt, "Show the Bash call");
    assert!((part_h(&app.rt, "output") - 400.0).abs() < 1.0, "Default scrolls the output in its 400-point box");
    let app = seq("everything");
    assert!(part_h(&app.rt, "result") > 3_000.0 * line_h - 1.0, "Everything draws it whole");

    let calls = [
        ("claude-subagent-badges", "Agent", "", "prose"),
        ("claude-tool-cards", "Bash", "wc", "script"),
        ("claude-tool-cards", "Read", "", "json"),
    ];
    for (name, tool, needle, body) in calls {
        assert!(keyed(&at_call(name, tool, needle, "default").rt, body).is_none(), "Default keeps {tool}'s input closed");
        assert!(keyed(&at_call(name, tool, needle, "inputs").rt, body).is_some(), "Inputs opens {tool}'s input");
        let all = at_call(name, tool, needle, "everything");
        assert!(keyed(&all.rt, body).is_some(), "Everything opens {tool}'s input");
        assert!(keyed(&all.rt, "result").is_some() || keyed(&all.rt, "report").is_some(), "and its output");
    }
}

#[test]
fn each_mode_folds_a_cards_result_bodies() {
    let results =
        [("claude-subagent-badges", "Agent", "", "report", "prose"), ("torture-formatting", "Bash", "seq 1 3000", "result", "terminal")];
    for (name, tool, needle, body, kind) in results {
        assert!(keyed(&at_call(name, tool, needle, "default").rt, body).is_none(), "Default keeps the {kind} result closed");
        let inputs = at_call(name, tool, needle, "inputs");
        assert!(keyed(&inputs.rt, body).is_none(), "Inputs keeps the {kind} result closed");
        let row = live(&inputs.rt).into_iter().any(|e| e.label.as_deref().is_some_and(|l| l.starts_with("Show the output · ")));
        assert!(row, "under a row saying how long the {kind} result is");
        let mut default = at_call(name, tool, needle, "default");
        press_labelled(&mut default.rt, &format!("Show the {tool} call"));
        let Some(open) = keyed(&default.rt, "output") else { panic!("no {kind} result once opened") };
        assert!(open.rect[3] <= 400.0 + 0.5, "Default holds the {kind} result in its 400-point box at most");
        let all = at_call(name, tool, needle, "everything");
        let Some(whole) = keyed(&all.rt, body) else { panic!("Everything draws the {kind} result") };
        assert!(whole.rect[3] > 0.0);
    }
}

/// `claude-edit-diff` renames `add` to `sum_two` in two Edits; each draws its diff in a box of its header and lines.
#[test]
fn a_diff_cards_box_has_a_definite_height_its_view_fills() {
    let app = at_call("claude-edit-diff", "Edit", "sum_two", "everything");
    let boxes: Vec<ElementInfo> =
        live(&app.rt).into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("diff:") && k.ends_with("-box"))).collect();
    let Some(edit) = boxes.first() else { panic!("no diff box") };
    let line_h = ccm_ui::tokens::theme(&Default::default(), true).font.t.mono_body.line_height;
    let lines = ((edit.rect[3] - 44.0) / line_h).round();
    assert!(lines >= 2.0 && (edit.rect[3] - (44.0 + lines * line_h)).abs() < 1.0, "the header and whole lines: {:?}", edit.rect);
    let Some(key) = edit.key.as_deref().and_then(|k| k.strip_suffix("-box")) else { panic!("unkeyed box") };
    let Some(view) = keyed(&app.rt, key) else { panic!("no diff view in {key}") };
    assert!((view.rect[3] - edit.rect[3]).abs() < 1.0, "the diff view fills its box");
    let texts: Vec<String> = live(&app.rt).into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t.contains("sum_two")), "the new side draws");
}

#[test]
fn conversation_mode_hides_cards() {
    let app = wc("conversation");
    assert!(keyed(&app.rt, "tool").is_none(), "no card header draws");
}
