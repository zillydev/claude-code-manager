//! I2: deltas are exact in the window. The file growing adds rows and grows the last turn in place; a slow tool's
//! result, landing in a later delta than its call, settles the call already drawn; the same delta twice changes
//! nothing.

use std::io::Write;

use ccm_domain::backend::transcript::{Block, ToolResult, TranscriptDelta, TurnKind};
use ccm_ui::state::WindowEvent;
use serde_json::Value;

use super::{drawn_rows, open, opened};
use crate::support::{Seed, settle};
use crate::test_app::session_file;

fn result_text(rt: &rune::Runtime<ccm_ui::State>, at: usize) -> Option<String> {
    let t = rt.state.transcript()?;
    let TurnKind::Assistant { blocks, .. } = &t.turns.get(at)?.kind else { return None };
    blocks.iter().find_map(|b| match b {
        Block::ToolCall { result, .. } => result.as_ref().map(|r| r.text.clone()),
        _ => None,
    })
}

/// `claude-unhosted-bg`'s Bash call, its CLI killed while it ran: a call with no result yet.
#[test]
fn a_late_result_settles_the_call_already_drawn_and_twice_changes_nothing() {
    let mut app = opened(Seed::new(), "claude-unhosted-bg");
    let rt = &mut app.rt;
    let (at, id) = {
        let turns = rt.state.transcript_view().turns();
        let calling = turns.iter().position(|t| matches!(&t.kind, TurnKind::Assistant { blocks, .. } if blocks.iter().any(|b| matches!(b, Block::ToolCall { result: None, .. }))));
        let Some(at) = calling else { panic!("no unresolved call") };
        let TurnKind::Assistant { blocks, .. } = &turns[at].kind else { unreachable!() };
        let id = blocks.iter().find_map(|b| if let Block::ToolCall { id, .. } = b { Some(id.clone()) } else { None }).unwrap_or_default();
        (at, id)
    };
    assert_eq!(result_text(rt, at), None);
    let view = rt.state.transcript_view().view().unwrap_or_else(|| panic!("a view"));
    let late = ToolResult::text(id.as_str(), "done after 150s", false);
    let delta = TranscriptDelta { from: u32::try_from(at + 1).unwrap_or(u32::MAX), results: vec![late], ..TranscriptDelta::default() };
    let (key, shared) = (rt.state.key().clone(), std::sync::Arc::clone(rt.state.shared()));
    shared.deliver(&key, WindowEvent::TranscriptDelta { view, delta: delta.clone() });
    settle(rt);
    assert_eq!(result_text(rt, at).as_deref(), Some("done after 150s"));
    let (rows, version) = (rt.state.transcript_view().rows().to_vec(), rt.state.transcript_view().version());
    shared.deliver(&key, WindowEvent::TranscriptDelta { view, delta });
    settle(rt);
    assert_eq!(rt.state.transcript_view().rows(), rows, "folding it again draws the same rows");
    assert_eq!(rt.state.transcript_view().version(), version, "nor does the list reread its keys");
}

/// Claude Code writes a reply's next content block as another line of the same message, then the next prompt.
#[test]
fn the_file_growing_adds_rows_and_grows_the_last_reply_in_place() {
    let mut app = Seed::new().copied().start();
    open(&mut app, "inbox/tokens");
    let before: Vec<String> = drawn_rows(&app.rt).into_iter().map(|(k, _)| k).collect();
    let file = session_file(&app.root, app.id("inbox/tokens"));
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{e}"));
    let lines: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let last = lines.iter().rev().find_map(|v| v["uuid"].as_str()).unwrap_or_default().to_owned();
    let Some(mut more) = lines.iter().rev().find(|v| v["type"] == "assistant").cloned() else { panic!("no reply") };
    more["uuid"] = "6a3f4c1e-0000-4000-8000-000000000001".into();
    more["parentUuid"] = last.into();
    more["message"]["content"] = serde_json::json!([{ "type": "text", "text": "And one more: Highlight." }]);
    let Some(mut prompt) = lines.iter().find(|v| v["type"] == "user" && v["message"]["content"].is_string()).cloned() else {
        panic!("no prompt")
    };
    prompt["uuid"] = "6a3f4c1e-0000-4000-8000-000000000002".into();
    prompt["parentUuid"] = "6a3f4c1e-0000-4000-8000-000000000001".into();
    prompt["message"]["content"] = "Thanks.".into();
    prompt["promptId"] = "6a3f4c1e-0000-4000-8000-000000000003".into();
    let mut out = std::fs::OpenOptions::new().append(true).open(&file).unwrap_or_else(|e| panic!("{e}"));
    writeln!(out, "{more}\n{prompt}").unwrap_or_else(|e| panic!("{e}"));
    app.poll_until("the grown file", |rt| drawn_rows(rt).len() == before.len() + 1);
    settle(&mut app.rt);
    let after: Vec<String> = drawn_rows(&app.rt).into_iter().map(|(k, _)| k).collect();
    assert_eq!(after[..before.len()], before[..], "the reply keeps its row");
    let says = super::texts_under(&app.rt, &before[before.len() - 1]).join(" ");
    assert!(says.contains("Highlight."), "the reply grew in place: {says}");
}
