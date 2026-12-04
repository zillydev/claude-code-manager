//! Find in a diff: `DiffView` paints no ranges in its lines, so the active match's line is selected (and no other
//! diff's) and lands in the middle of its 300-point box and the box in the middle of the transcript, or with the diff
//! drawn whole, the line in the middle of the transcript; a match in a diff's file heading is painted on it.

use ccm_domain::backend::transcript::{Block, ToolResult, Turn, TurnKind};
use ccm_ui::State;
use rune::Runtime;
use rune_kit::diff::{LineRange, LineRef, Side};

use super::find::{count, find, marks, pause, window};
use super::{turn, user, viewport};
use crate::support::{click, cmd, settle, type_text};

/// A prompt, and a reply whose one Edit adds `needle` to line 50 of a 60-line file, between ten exchanges each side.
fn long_edit() -> Vec<Turn> {
    let filler =
        |at: &'static str| (0..10).flat_map(move |i| [user(&format!("{at}u{i}"), "More."), super::reply(&format!("{at}a{i}"), "Sure.")]);
    filler("before").chain(edit()).chain(filler("after")).collect()
}

fn edit() -> Vec<Turn> {
    let old: String = (1..=60).map(|i| format!("line {i}\n")).collect();
    let new = old.replace("line 50\n", "line 50 needle\n");
    let input = serde_json::json!({ "file_path": "/fake/notes.txt", "old_string": old, "new_string": new }).to_string();
    let result = ToolResult::text("t1", "updated", false);
    let call = Block::ToolCall { id: "t1".into(), name: "Edit".into(), input_json: input, summary: String::new(), result: Some(result) };
    vec![user("u1", "Edit it."), turn("a1", TurnKind::Assistant { model: None, effort: None, blocks: vec![call] })]
}

/// The bar open with the tools toggle on, searching `q`.
fn find_in_tools(rt: &mut Runtime<State>, q: &str) {
    cmd(rt, 'f');
    click(rt, "find-bar-tools");
    type_text(rt, q);
    pause(rt);
}

/// The centre y of the live element keyed `key` under a path holding `under`, and that of `under`'s box.
fn centre(rt: &Runtime<State>, under: &str, key: &str) -> Option<f32> {
    let e = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key) && e.path.contains(under))?;
    Some(e.rect[1] + e.rect[3] / 2.0)
}

#[test]
fn a_match_on_a_diff_line_selects_it_and_lands_it_in_the_middle_of_its_box_and_the_transcript() {
    let mut rt = window(long_edit());
    find_in_tools(&mut rt, "needle");
    assert_eq!(count(&rt), (1, 1));
    let Some(found) = rt.state.transcript_view().found_line() else { panic!("the match is on a diff line") };
    let line = LineRef::new(Side::New, 50);
    assert_eq!(found.line, line);
    assert_eq!(rt.state.transcript_view().diff(&found.key).selection(), Some(LineRange::line(0, line)), "the line is selected");
    let lh = 18.0;
    let row = centre(&rt, &format!("{}/", found.key), "df0.n50").unwrap_or_else(|| panic!("line 50 is drawn"));
    let frame = centre(&rt, &found.row, &format!("{}-box", found.key)).unwrap_or_else(|| panic!("the diff's box"));
    assert!((row - frame).abs() <= lh, "line 50 at {row} sits mid-box at {frame} in Default's 300-point box");
    let [_, top, _, h] = viewport(&rt);
    assert!((frame - (top + h / 2.0)).abs() <= lh, "the box sits mid-transcript: {frame} vs {}", top + h / 2.0);

    rt.update(|s, _| s.set_mode("everything"));
    settle(&mut rt);
    crate::support::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    settle(&mut rt);
    let row = centre(&rt, &format!("{}/", found.key), "df0.n50").unwrap_or_else(|| panic!("line 50 is drawn"));
    let [_, top, _, h] = viewport(&rt);
    assert!((row - (top + h / 2.0)).abs() <= lh, "drawn whole, the line sits mid-transcript: {row} vs {}", top + h / 2.0);
}

#[test]
fn a_match_in_a_diffs_heading_is_painted_and_selects_no_line() {
    let mut rt = window(long_edit());
    find_in_tools(&mut rt, "notes.txt");
    let tv = rt.state.transcript_view();
    assert!(count(&rt).1 >= 1);
    assert_eq!(tv.found_line(), None, "a heading is no line");
    let heading: Vec<String> = marks(&rt).into_iter().filter(|(p, _)| p.contains("heading")).map(|(_, w)| w).collect();
    assert!(heading.iter().any(|w| w == "notes.txt"), "painted on the diff's heading: {:?}", marks(&rt));
    let key = ccm_ui::state::transcript::diff_key("turn:a1", 0);
    assert_eq!(rt.state.transcript_view().diff(&key).selection(), None);
    find(&mut rt, "");
}
