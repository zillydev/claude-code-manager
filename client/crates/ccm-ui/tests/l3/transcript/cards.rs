//! Tool cards in the window: a header opens and closes every part, a closed part's row opens it, a clamp lifts, each
//! mode sizes a card's bodies, a diff's box is a definite height its diff view fills, and images draw as thumbnails
//! that open in the lightbox until Escape. Each test opens the `idle` session holding just the turns it needs, taken
//! from the `cards` and `torture-formatting` scenarios.

use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use ccm_ui::State;
use ccm_ui::state::Surface;
use rune::{ElementInfo, Runtime};

use super::{first_idle, idle_with, opened, texts_under};
use crate::session_rows::ns;
use crate::support::{data, escape, press_labelled, settle, sid};

/// `scenario`'s session `n`: the first reply calling `tool` and the prompt before it.
fn exchange(scenario: &str, n: u32, tool: &str) -> Vec<Turn> {
    exchange_with(scenario, n, tool, "")
}

/// The first reply calling `tool` with input holding `needle`, and the prompt before it.
fn exchange_with(scenario: &str, n: u32, tool: &str, needle: &str) -> Vec<Turn> {
    let d = data(scenario);
    let Some(t) = d.transcripts.get(&sid(&ns(n))) else { panic!("no session {n:x}") };
    let calls = |turn: &Turn| match &turn.kind {
        TurnKind::Assistant { blocks, .. } => {
            blocks.iter().any(|b| matches!(b, Block::ToolCall { name, input_json, .. } if name == tool && input_json.contains(needle)))
        }
        _ => false,
    };
    let Some(at) = t.turns.iter().position(calls) else { panic!("no {tool} call in {n:x}") };
    t.turns[at.saturating_sub(1)..=at].to_vec()
}

/// The window on those turns in mode `mode`, images decoded.
fn window(turns: Vec<Turn>, mode: &str) -> Runtime<State> {
    let (_, mut rt) = opened(idle_with(turns), first_idle(), ccm_ui::tokens::WINDOW);
    rt.update(|s, _| s.set_mode(mode));
    rt.state.transcript_view().images.wait();
    settle(&mut rt);
    rt
}

fn live(rt: &Runtime<State>) -> Vec<ElementInfo> {
    rt.elements().into_iter().filter(|e| !e.exiting && e.visible[3] > 0.0).collect()
}

fn keyed(rt: &Runtime<State>, key: &str) -> Option<ElementInfo> {
    live(rt).into_iter().find(|e| e.key.as_deref() == Some(key))
}

fn labelled(rt: &Runtime<State>, label: &str) -> Option<ElementInfo> {
    live(rt).into_iter().find(|e| e.label.as_deref() == Some(label))
}

fn has_key_starting(rt: &Runtime<State>, prefix: &str) -> bool {
    live(rt).iter().any(|e| e.key.as_deref().is_some_and(|k| k.starts_with(prefix)))
}

fn text_of(rt: &Runtime<State>, key: &str) -> String {
    keyed(rt, key).and_then(|e| e.text).unwrap_or_else(|| panic!("no text keyed {key:?}"))
}

#[test]
fn a_cards_header_opens_every_part_and_closes_them_again() {
    let mut rt = window(exchange("cards", 0xe01, "Bash"), "default");
    assert!(keyed(&rt, "script").is_none(), "Default draws the card closed");
    press_labelled(&mut rt, "Show the Bash call");
    assert!(text_of(&rt, "script").ends_with("cargo test -p ccm-core 2>&1 | tail -3"));
    assert!(text_of(&rt, "result").starts_with("test result: ok."), "the output opens with the input");
    press_labelled(&mut rt, "Hide the Bash call");
    assert!(keyed(&rt, "script").is_none() && keyed(&rt, "result").is_none());
}

#[test]
fn a_card_opens_and_closes_in_the_frame_that_commits_it() {
    let mut rt = window(exchange("cards", 0xe01, "Bash"), "default");
    for label in ["Show the Bash call", "Hide the Bash call"] {
        let Some(e) = labelled(&rt, label) else { panic!("nothing labelled {label:?}") };
        let (x, y) = (e.visible[0] + e.visible[2] / 2.0, e.visible[1] + e.visible[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(rt.double_click_interval + 0.01);
        crate::motion::still(&mut rt, label);
    }
}

#[test]
fn a_closed_part_says_what_it_holds_and_opens_on_a_press() {
    let mut rt = window(exchange("cards", 0xe01, "Bash"), "inputs");
    assert!(keyed(&rt, "script").is_some(), "Inputs opens the input");
    assert!(keyed(&rt, "result").is_none());
    press_labelled(&mut rt, "Show the output · 3 lines");
    assert!(text_of(&rt, "result").contains("1 ignored"));
    assert!(has_key_starting(&rt, "changes:"), "Inputs opens diffs, so the changed files draw");
}

#[test]
fn a_clamp_shows_its_first_lines_fading_out_and_lifts_to_all_of_them() {
    let mut rt = window(seq(), "truncated");
    assert_eq!(text_of(&rt, "result").lines().count(), 15, "Truncated shows fifteen lines of the output");
    assert!(keyed(&rt, "fade").is_some(), "the cut fades out");
    press_labelled(&mut rt, "show all 10000 lines");
    assert_eq!(text_of(&rt, "result").lines().count(), 10_000);
    assert!(keyed(&rt, "fade").is_none());
    let toggle = rt.elements().into_iter().any(|e| !e.exiting && e.label.as_deref() == Some("show less"));
    assert!(toggle, "the lifted body offers to clamp again under its last line");
}

/// The renderer torture's ten-thousand-line result.
fn seq() -> Vec<Turn> {
    exchange_with("torture-formatting", 0xb01, "Bash", "seq 10000")
}

/// The box an open part draws in: a scroll box's viewport, a clamp's column or the body's own box.
fn part_h(rt: &Runtime<State>, key: &str) -> f32 {
    keyed(rt, key).map_or_else(|| panic!("no {key:?}"), |e| e.rect[3])
}

#[test]
fn each_mode_sizes_a_cards_bodies_in_its_box_its_clamp_or_whole() {
    let line_h = ccm_ui::tokens::theme(&Default::default(), true).font.t.mono_body.line_height;
    let mut rt = window(seq(), "default");
    press_labelled(&mut rt, "Show the Bash call");
    assert!((part_h(&rt, "output") - 400.0).abs() < 1.0, "Default scrolls the output in its 400-point box");
    let rt = window(seq(), "everything");
    assert!(part_h(&rt, "result") > 10_000.0 * line_h - 1.0, "Everything draws it whole");

    let edit = || exchange_with("torture-formatting", 0xb01, "Edit", "values.rs");
    let mut rt = window(edit(), "default");
    press_labelled(&mut rt, "Show the Edit call");
    let boxed = |rt: &Runtime<State>| {
        live(rt).into_iter().find(|e| e.key.as_deref().is_some_and(|k| k.ends_with("-box") && k.starts_with("diff:")))
    };
    let Some(scroll) = boxed(&rt) else { panic!("no diff box") };
    assert!((scroll.rect[3] - 300.0).abs() < 1.0, "Default holds a long diff in its 300-point box");
    let rt = window(edit(), "truncated");
    let Some(clamp) = boxed(&rt) else { panic!("no diff box") };
    assert!((clamp.rect[3] - (44.0 + 30.0 * line_h)).abs() < 1.0, "Truncated shows the header and thirty lines");
    assert!(labelled(&rt, "show all 4000 lines").is_some());

    for (tool, body) in [("Agent", "prose"), ("Bash", "script"), ("Read", "json"), ("AskUserQuestion", "question")] {
        let turns = only(0xe01, tool, if tool == "AskUserQuestion" { 3 } else { 0 });
        assert!(keyed(&window(turns.clone(), "default"), body).is_none(), "Default keeps {tool}'s input closed");
        assert!(keyed(&window(turns.clone(), "inputs"), body).is_some(), "Inputs opens {tool}'s input");
        let all = window(turns, "everything");
        assert!(keyed(&all, body).is_some(), "Everything opens {tool}'s input");
        assert!(keyed(&all, "result").is_some() || keyed(&all, "no-result").is_some(), "and its output");
    }
}

/// `cards` session `n`'s reply holding the `nth` (from 0) call of `tool`, with that call alone, and its prompt.
fn only(n: u32, tool: &str, nth: usize) -> Vec<Turn> {
    let mut turns = exchange("cards", n, tool);
    if let TurnKind::Assistant { blocks, .. } = &mut turns[1].kind {
        let mut seen = 0;
        blocks.retain(|b| match b {
            Block::ToolCall { name, .. } if name == tool => {
                seen += 1;
                seen == nth + 1
            }
            _ => false,
        });
    }
    turns
}

#[test]
fn each_mode_folds_a_cards_result_bodies_and_a_checklist() {
    let results =
        [(0xe01, "Agent", 0, "result", "one line"), (0xe01, "Agent", 1, "report", "prose"), (0xe01, "Bash", 0, "result", "terminal")];
    for (n, tool, nth, body, kind) in results {
        let turns = only(n, tool, nth);
        assert!(keyed(&window(turns.clone(), "default"), body).is_none(), "Default keeps the {kind} result closed");
        let inputs = window(turns.clone(), "inputs");
        assert!(keyed(&inputs, body).is_none(), "Inputs keeps the {kind} result closed");
        let row = live(&inputs).into_iter().any(|e| e.label.as_deref().is_some_and(|l| l.starts_with("Show the output · ")));
        assert!(row, "under a row saying how long the {kind} result is");
        let mut default = window(turns.clone(), "default");
        press_labelled(&mut default, &format!("Show the {tool} call"));
        let Some(open) = keyed(&default, "output") else { panic!("no {kind} result once opened") };
        assert!(open.rect[3] <= 400.0 + 0.5, "Default holds the {kind} result in its 400-point box at most");
        let all = window(turns, "everything");
        let Some(whole) = keyed(&all, body) else { panic!("Everything draws the {kind} result") };
        assert!(whole.rect[3] > 0.0);
    }
    let steps = only(0xe02, "update_steps", 0);
    assert!(keyed(&window(steps.clone(), "default"), "prose").is_none(), "Default keeps the checklist closed");
    assert!(keyed(&window(steps.clone(), "inputs"), "prose").is_some(), "Inputs opens it");
    let all = window(steps, "everything");
    assert!(texts_under(&all, "prose").iter().any(|t| t.contains("Ship")), "Everything draws the steps");
}

#[test]
fn a_diff_cards_box_has_a_definite_height_its_view_fills() {
    let rt = window(exchange("cards", 0xe01, "Edit"), "everything");
    let boxes: Vec<ElementInfo> =
        live(&rt).into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("diff:") && k.ends_with("-box"))).collect();
    assert_eq!(boxes.len(), 4, "Edit, Write, MultiEdit and NotebookEdit draw diffs");
    let line_h = ccm_ui::tokens::theme(&Default::default(), true).font.t.mono_body.line_height;
    let edit = &boxes[0];
    assert!((edit.rect[3] - (44.0 + 5.0 * line_h)).abs() < 1.0, "the header and five lines: {:?}", edit.rect);
    let Some(key) = edit.key.as_deref().and_then(|k| k.strip_suffix("-box")) else { panic!("unkeyed box") };
    let Some(view) = keyed(&rt, key) else { panic!("no diff view in {key}") };
    assert!((view.rect[3] - edit.rect[3]).abs() < 1.0, "the diff view fills its box");
    let texts: Vec<String> = live(&rt).into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t.contains("format!(\"{}#{inode}\", p.display())")), "the new side draws");
}

/// One wheel past the top of any reply here.
const TO_TOP: f32 = 1.0e6;

#[test]
fn images_draw_as_thumbnails_that_open_in_the_lightbox_until_escape() {
    let mut rt = window(exchange("cards", 0xe01, "Read"), "everything");
    super::wheel(&mut rt, TO_TOP);
    let images: Vec<ElementInfo> = live(&rt).into_iter().filter(|e| e.key.as_deref() == Some("image-0")).collect();
    let Some(thumb) = images.iter().find(|e| e.path.contains("result-images")) else {
        panic!("no thumbnail in the Read card's result: {:?}", images.iter().map(|e| &e.path).collect::<Vec<_>>())
    };
    let edge = 2.0 * ccm_ui::tokens::size::BORDER;
    assert_eq!((thumb.rect[2].round(), thumb.rect[3].round()), (48.0 + edge, 32.0 + edge), "a small image at its own size in its border");

    let d = data("cards");
    let Some(t) = d.transcripts.get(&sid(&ns(0xe01))) else { panic!("no session") };
    let mut rt2 = window(t.turns[..2].to_vec(), "default");
    super::wheel(&mut rt2, TO_TOP);
    assert!(keyed(&rt2, "image-0").is_some(), "the prompt's image under its bubble");
    press_labelled(&mut rt2, "Image 1, click to view");
    assert!(keyed(&rt2, "lightbox-image").is_some());
    assert!(rt2.state.overlays.layers().iter().any(|l| matches!(l.surface, Surface::Lightbox(_))));
    escape(&mut rt2);
    settle(&mut rt2);
    assert!(keyed(&rt2, "lightbox-image").is_none(), "Escape closes the lightbox first");
    rt.update(|s, _| s.close_image());
}

#[test]
fn conversation_mode_hides_cards_but_keeps_an_answered_question() {
    let rt = window(exchange("cards", 0xe01, "AskUserQuestion"), "conversation");
    assert!(keyed(&rt, "tool").is_none(), "no card header draws");
    assert_eq!(live(&rt).iter().filter(|e| e.key.as_deref() == Some("ask-answer")).count(), 3, "three answers stay");
}

#[test]
fn an_empty_result_is_a_box_of_its_padding_alone() {
    let rt = window(exchange_with("cards", 0xe01, "Bash", "touch NOTES.md"), "everything");
    let all = live(&rt);
    let says = |b: &ElementInfo| all.iter().any(|e| e.path.starts_with(&format!("{}/", b.path)) && e.key.as_deref() == Some("result"));
    let boxes: Vec<&ElementInfo> = all.iter().filter(|e| e.key.as_deref() == Some("output-box") && !says(e)).collect();
    let [only] = boxes.as_slice() else { panic!("one empty result box: {}", boxes.len()) };
    let c = ccm_ui::tokens::theme(&ccm_domain::backend::Config::default(), true).chat();
    assert!((only.rect[3] - 2.0 * c.bubble_y).abs() < 0.5, "{} tall, its padding is {}", only.rect[3], 2.0 * c.bubble_y);
}
