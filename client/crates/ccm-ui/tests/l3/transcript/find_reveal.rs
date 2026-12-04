//! What find shows: highlights on the very characters matched, in Markdown and inside a card; the tool-calls toggle
//! reaching into collapsed bodies, which open while the active match is in them; the reader's ▾ keeping one closed
//! until the active match leaves its row; the ruler's marks; and the active match scrolled into view.

use ccm_domain::backend::transcript::{Block, ToolResult, Turn, TurnKind};
use ccm_ui::State;
use ccm_ui::state::transcript::{Part, RowKind};
use rune::Runtime;

use super::find::{active_mark, alphas, count, find, marks, window};
use super::{long, reply, turn, user, viewport, wheel};
use crate::support::{click, cmd, cmd_shift, rect, settle};

fn bash(uuid: &str, out: &str) -> Turn {
    let call = Block::ToolCall {
        id: format!("t-{uuid}"),
        name: "Bash".into(),
        input_json: r#"{"command":"ls"}"#.into(),
        summary: "ls".into(),
        result: Some(ToolResult::text(format!("t-{uuid}"), out, false)),
    };
    turn(uuid, TurnKind::Assistant { model: None, effort: None, blocks: vec![call] })
}

/// Whether the card in turn `uuid`'s first block draws its result open.
fn result_open(rt: &Runtime<State>, uuid: &str) -> bool {
    let tv = rt.state.transcript_view();
    let row = tv.rows().iter().find(|r| r.key == format!("turn:{uuid}"));
    matches!(row.map(|r| &r.kind), Some(RowKind::Turn(tr)) if tr.is_open(Some(0), Part::Output))
}

/// A press on the card header labelled `label`.
fn press_header(rt: &mut Runtime<State>, label: &str) {
    let Some(e) = rt.elements().into_iter().find(|e| e.label.as_deref() == Some(label) && !e.exiting) else { panic!("no {label:?}") };
    let (x, y) = (e.visible[0] + e.visible[2] / 2.0, e.visible[1] + e.visible[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(rt.double_click_interval + 0.01);
    settle(rt);
}

#[test]
fn a_match_paints_the_characters_drawn_in_markdown_and_in_a_card() {
    let mut rt = window(alphas());
    find(&mut rt, "alpha in bold");
    assert_eq!(count(&rt), (1, 1), "Markdown is searched as drawn, without its `**`");
    let painted: Vec<String> = marks(&rt).into_iter().filter(|(p, _)| p.contains("turn:a1")).map(|(_, w)| w).collect();
    assert_eq!(painted.concat(), "alpha in bold", "the marks cover the drawn words: {painted:?}");
    find(&mut rt, "");
    crate::support::type_text(&mut rt, "**alpha");
    super::find::pause(&mut rt);
    assert_eq!(count(&rt), (0, 0), "the Markdown's own syntax is not text");
    click(&mut rt, "find-bar-tools");
    crate::support::press(&mut rt, rune::Key::Backspace, rune::Mods { cmd: true, ..rune::Mods::default() });
    crate::support::type_text(&mut rt, "beta.txt");
    super::find::pause(&mut rt);
    assert_eq!(count(&rt), (1, 1), "the Bash result, with the tools toggle on");
    assert!(result_open(&rt, "a2"), "its result opens to show it");
    let Some((path, words)) = active_mark(&rt) else { panic!("no active mark") };
    assert_eq!(words, "beta.txt");
    assert!(path.contains("turn:a2") && path.contains("output-box"), "painted in the card's result: {path}");
}

#[test]
fn the_tools_toggle_reaches_into_collapsed_results_and_their_bodies_close_again_without_it() {
    let mut rt = window(alphas());
    find(&mut rt, "beta.txt");
    assert_eq!(count(&rt), (0, 0), "a collapsed result is not searched without the toggle");
    click(&mut rt, "find-bar-tools");
    assert_eq!(count(&rt), (1, 1));
    assert!(result_open(&rt, "a2"));
    click(&mut rt, "find-bar-tools");
    assert!(!result_open(&rt, "a2"), "off again, it closes");
    click(&mut rt, "find-bar-tools");
    assert!(result_open(&rt, "a2"));
    crate::support::escape(&mut rt);
    assert!(!result_open(&rt, "a2"), "closing the bar closes it");
}

#[test]
fn closing_a_body_find_opened_keeps_it_closed_until_the_active_match_leaves_its_row() {
    let turns = vec![user("u1", "beta first"), bash("a2", "beta.txt"), user("u3", "beta last")];
    let mut rt = window(turns);
    find(&mut rt, "beta");
    click(&mut rt, "find-bar-tools");
    assert_eq!(count(&rt), (1, 3));
    cmd(&mut rt, 'g');
    assert!(result_open(&rt, "a2"), "the active match opens the result");
    press_header(&mut rt, "Hide the Bash call");
    assert!(!result_open(&rt, "a2"), "the reader's ▾ closes it");
    assert_eq!(count(&rt), (2, 3), "the match stays active");
    rt.frame(0.0);
    assert!(!result_open(&rt, "a2"), "and it stays closed while the match is on its row");
    cmd(&mut rt, 'g');
    assert_eq!(count(&rt).0, 3);
    assert!(!result_open(&rt, "a2"), "moved off, it shows the reader's choice");
    cmd_shift(&mut rt, 'g');
    assert_eq!(count(&rt).0, 2);
    assert!(result_open(&rt, "a2"), "back on its row, find opens it again");
}

#[test]
fn the_ruler_marks_each_row_with_a_match_and_a_press_goes_there() {
    let (_backend, mut rt) = long();
    find(&mut rt, "module 7.");
    let (_, n) = count(&rt);
    assert!(n > 10, "{n}");
    let tv = rt.state.transcript_view();
    let rows: Vec<usize> = tv
        .rows()
        .iter()
        .enumerate()
        .filter(|(_, r)| matches!(&r.kind, RowKind::Turn(tr) if !tr.found.is_empty()))
        .map(|(i, _)| i)
        .collect();
    let ticks: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).filter(|k| k.starts_with("ruler-")).collect();
    assert_eq!(ticks.len(), rows.len(), "a mark per row holding a match");
    let [rx, ry, rw, rh] = rect(&rt, "find-ruler");
    let [vx, vy, vw, vh] = viewport(&rt);
    assert!((rx + rw - (vx + vw)).abs() < 1.0 && ry >= vy - 1.0 && ry + rh <= vy + vh + 1.0, "over the scroll's right edge");
    let last = format!("ruler-{}", rows[rows.len() - 1]);
    let [_, ly, ..] = rect(&rt, &last);
    let [_, fy, ..] = rect(&rt, &format!("ruler-{}", rows[0]));
    assert!(ly > fy, "marks run down the strip in order");
    click(&mut rt, &last);
    settle(&mut rt);
    let (active, _) = count(&rt);
    let hit = &rt.state.transcript_view().search().hits()[active - 1];
    assert_eq!(rt.state.transcript_view().rows()[rows[rows.len() - 1]].turn, hit.turn, "the press makes that row's match active");
    let Some((_, words)) = active_mark(&rt) else { panic!("the active match is mounted") };
    assert_eq!(words, "module 7.");
}

#[test]
fn stepping_scrolls_the_active_match_into_the_middle_of_the_transcript() {
    let (_backend, mut rt) = long();
    find(&mut rt, "module 7.");
    let [_, vy, _, vh] = viewport(&rt);
    for _ in 0..3 {
        cmd(&mut rt, 'g');
        settle(&mut rt);
        let Some(mark) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("find-active")) else {
            panic!("active match not mounted")
        };
        let mid = mark.rect[1] + mark.rect[3] / 2.0;
        assert!((mid - (vy + vh / 2.0)).abs() < vh * 0.1, "centred: {mid} in {vy}..{}", vy + vh);
    }
}

#[test]
fn scrolling_with_the_bar_open_never_builds_the_view() {
    let (_backend, mut rt) = long();
    find(&mut rt, "module 7.");
    let ticks =
        |rt: &Runtime<State>| rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("ruler-"))).count();
    let shown = ticks(&rt);
    let [x, y, w, h] = viewport(&rt);
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    settle(&mut rt);
    let before = rt.state.view_stats.views();
    for step in [-600.0, 600.0] {
        for _ in 0..15 {
            wheel(&mut rt, step);
        }
    }
    assert_eq!(rt.state.view_stats.views() - before, 0, "rows measured on the way leave the ruler and the view alone");
    assert_eq!(ticks(&rt), shown, "the ruler stays up");
}

#[test]
fn a_match_in_a_scrolling_box_of_a_row_taller_than_the_transcript_lands_in_the_middle() {
    let prose: Vec<String> = (0..80).map(|i| format!("Paragraph {i} of the long reply.")).collect();
    let out: Vec<String> = (0..200).map(|i| if i == 150 { "the needle line".to_owned() } else { format!("line {i}") }).collect();
    let call = Block::ToolCall {
        id: "t-a2".into(),
        name: "Bash".into(),
        input_json: r#"{"command":"ls"}"#.into(),
        summary: "ls".into(),
        result: Some(ToolResult::text("t-a2", out.join("\n"), false)),
    };
    let blocks = vec![Block::Text { text: prose.join("\n\n") }, call];
    let turns = vec![user("u1", "Go."), turn("a2", TurnKind::Assistant { model: None, effort: None, blocks }), reply("a3", "Done.")];
    let mut rt = window(turns);
    find(&mut rt, "needle");
    click(&mut rt, "find-bar-tools");
    settle(&mut rt);
    assert_eq!(count(&rt), (1, 1));
    let [_, vy, _, vh] = viewport(&rt);
    let Some(mark) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("find-active")) else { panic!("not mounted") };
    assert!(mark.visible[3] > 0.0, "the active match shows: {:?} in {vy}..{}", mark.rect, vy + vh);
    let mid = mark.rect[1] + mark.rect[3] / 2.0;
    assert!((mid - (vy + vh / 2.0)).abs() < vh * 0.1, "centred: {mid} in {vy}..{}", vy + vh);
}
