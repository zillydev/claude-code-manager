//! I2: deltas are exact in the window. The file growing adds rows and grows the last turn in place; a slow tool's
//! result, landing in a later delta than its call, settles the call already drawn; the same delta twice changes
//! nothing.

use ccm_domain::backend::transcript::{Block, ToolResult, TranscriptDelta, TurnKind};
use ccm_ui::state::WindowEvent;

use super::{drawn_rows, first_idle, idle_with, opened, reply, turn, user};
use crate::support::{settle, sid};

fn result_text(rt: &rune::Runtime<ccm_ui::State>, at: usize) -> Option<String> {
    let t = rt.state.transcript()?;
    let TurnKind::Assistant { blocks, .. } = &t.turns.get(at)?.kind else { return None };
    blocks.iter().find_map(|b| match b {
        Block::ToolCall { result, .. } => result.as_ref().map(|r| r.text.clone()),
        _ => None,
    })
}

#[test]
fn a_late_result_settles_the_call_already_drawn_and_twice_changes_nothing() {
    let call =
        Block::ToolCall { id: "toolu_slow".into(), name: "Bash".into(), input_json: "{}".into(), summary: "sleep 9".into(), result: None };
    let calling = turn("a1", TurnKind::Assistant { model: None, effort: None, blocks: vec![call] });
    let (_backend, mut rt) = opened(idle_with(vec![user("u1", "Wait for it."), calling]), first_idle(), ccm_ui::tokens::WINDOW);
    assert_eq!(result_text(&rt, 1), None);
    let view = rt.state.transcript_view().view().unwrap_or_else(|| panic!("a view"));
    let late = ToolResult::text("toolu_slow", "done after 9s", false);
    let delta = TranscriptDelta { from: 2, results: vec![late], ..TranscriptDelta::default() };
    let (key, shared) = (rt.state.key().clone(), std::sync::Arc::clone(rt.state.shared()));
    shared.deliver(&key, WindowEvent::TranscriptDelta { view, delta: delta.clone() });
    settle(&mut rt);
    assert_eq!(result_text(&rt, 1).as_deref(), Some("done after 9s"));
    let (rows, version) = (rt.state.transcript_view().rows().to_vec(), rt.state.transcript_view().version());
    shared.deliver(&key, WindowEvent::TranscriptDelta { view, delta });
    settle(&mut rt);
    assert_eq!(rt.state.transcript_view().rows(), rows, "folding it again draws the same rows");
    assert_eq!(rt.state.transcript_view().version(), version, "nor does the list reread its keys");
}

#[test]
fn the_file_growing_adds_rows_and_grows_the_last_reply_in_place() {
    let (backend, mut rt) = opened(idle_with(vec![user("u1", "Go."), reply("a1", "Working")]), first_idle(), ccm_ui::tokens::WINDOW);
    let before: Vec<String> = drawn_rows(&rt).into_iter().map(|(k, _)| k).collect();
    assert_eq!(before, ["turn:u1", "turn:a1"]);
    let grown =
        TranscriptDelta { from: 1, turns: vec![reply("a1", "Working on it, done."), user("u2", "Thanks.")], ..TranscriptDelta::default() };
    backend.hooks().inject_delta(&sid(first_idle()), &grown);
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    let after: Vec<String> = drawn_rows(&rt).into_iter().map(|(k, _)| k).collect();
    assert_eq!(after, ["turn:u1", "turn:a1", "turn:u2"], "the reply keeps its row");
    let says = super::texts_under(&rt, "turn:a1").join(" ");
    assert!(says.contains("Working on it, done."), "{says}");
}
