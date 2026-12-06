//! `TestApp` over the store fixtures: every captured session lists, the Claude ones open through the real input path
//! to the turns their CLI wrote, the 2,000-turn generator builds a session the app reads whole, and a mutating app
//! works on a copy.

use ccm_domain::Provider;
use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use ccm_ui::State;
use rune::Runtime;

use crate::support::{click, reveal};
use crate::test_app::{TestApp, long_session};

/// Opens fixture `name`'s session from the list and waits until its turns have loaded.
fn open(app: &mut TestApp, name: &str) -> Vec<Turn> {
    let id = app.id(name).to_owned();
    let key = format!("session:{id}");
    reveal(&mut app.rt, &key);
    click(&mut app.rt, &key);
    let shown = |rt: &Runtime<State>| {
        rt.state.transcript_view().session().is_some_and(|s| s.as_str() == id) && !rt.state.transcript_view().turns().is_empty()
    };
    app.pump_until(&format!("{name}'s turns"), shown);
    app.rt.state.transcript_view().turns().to_vec()
}

fn blocks(turns: &[Turn]) -> impl Iterator<Item = &Block> {
    turns.iter().flat_map(|t| if let TurnKind::Assistant { blocks, .. } = &t.kind { blocks.as_slice() } else { &[] })
}

fn tool_calls(turns: &[Turn]) -> Vec<(&str, Option<&ccm_domain::backend::transcript::ToolResult>)> {
    blocks(turns)
        .filter_map(|b| if let Block::ToolCall { name, result, .. } = b { Some((name.as_str(), result.as_ref())) } else { None })
        .collect()
}

#[test]
fn every_fixture_session_is_listed_under_its_provider() {
    let app = TestApp::read_only();
    let rows = app.rt.state.rows();
    for (name, id) in &app.ids {
        let row = rows.iter().find(|r| r.id.as_str() == id).unwrap_or_else(|| panic!("{name} ({id}) is not listed"));
        let want = if name.starts_with("agy-") { Provider::Agy } else { Provider::Claude };
        assert_eq!(row.provider, want, "{name}");
    }
}

/// An Edit's diff is drawn from its input (`file_changes` is Bash's `bashEditDiff`).
#[test]
fn a_captured_edit_opens_with_the_strings_its_diff_is_drawn_from() {
    let mut app = TestApp::read_only();
    let turns = open(&mut app, "claude-edit-diff");
    let edit = blocks(&turns).find_map(|b| match b {
        Block::ToolCall { name, input_json, result, .. } if name == "Edit" => Some((input_json.clone(), result.clone())),
        _ => None,
    });
    let Some((input, Some(result))) = edit else { panic!("no settled Edit: {:?}", tool_calls(&turns)) };
    assert!(input.contains("old_string") && input.contains("def sum_two"), "{input}");
    assert!(!result.is_error, "{result:?}");
}

#[test]
fn summarized_thinking_reads_as_text() {
    let mut app = TestApp::read_only();
    let turns = open(&mut app, "claude-reasoning");
    let thought = blocks(&turns).find_map(|b| if let Block::Thinking { text, .. } = b { Some(text.as_str()) } else { None });
    assert!(thought.is_some_and(|t| t.contains("ball")), "{thought:?}");
}

#[test]
fn every_tool_card_holds_its_result_and_a_failed_command_is_an_error() {
    let mut app = TestApp::read_only();
    let calls = tool_calls(&open(&mut app, "claude-tool-cards")).into_iter().map(|(n, r)| (n.to_owned(), r.cloned())).collect::<Vec<_>>();
    assert!(calls.len() >= 6 && calls.iter().all(|(_, r)| r.is_some()), "{calls:?}");
    assert!(calls.iter().any(|(n, r)| n == "Bash" && r.as_ref().is_some_and(|r| r.is_error)), "ls no-such-file failed: {calls:?}");
}

#[test]
fn an_agent_call_opens_with_its_result() {
    let mut app = TestApp::read_only();
    let turns = open(&mut app, "claude-subagent-badges");
    assert!(tool_calls(&turns).iter().any(|(n, r)| *n == "Agent" && r.is_some()), "{:?}", tool_calls(&turns));
}

#[test]
fn a_call_its_cli_died_in_stays_unresolved() {
    let mut app = TestApp::read_only();
    let turns = open(&mut app, "claude-unhosted-bg");
    assert!(matches!(tool_calls(&turns).last(), Some(("Bash", None))), "{:?}", tool_calls(&turns));
}

/// `agy -p` (1.5.25) writes no `transcript_full.jsonl`: the session opens from its database alone.
#[test]
fn an_agy_session_with_no_export_opens_with_its_tool_cards() {
    let mut app = TestApp::read_only();
    let turns = open(&mut app, "agy-tool-cards");
    let calls = tool_calls(&turns);
    let names: Vec<&str> = calls.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, ["run_command", "read_file", "run_command", "run_command", "write_file", "edit_file"], "{calls:?}");
    assert!(calls.iter().all(|(_, r)| r.is_some_and(|r| !r.is_error && !r.text.is_empty())), "{calls:?}");
    assert!(calls.iter().any(|(_, r)| r.is_some_and(|r| r.text.contains("Shopping: eggs, milk."))), "read notes.md: {calls:?}");
    let text: String = blocks(&turns).filter_map(|b| if let Block::Text { text } = b { Some(text.as_str()) } else { None }).collect();
    assert!(text.contains("finished"), "the closing reply: {text}");
}

#[test]
fn the_torture_session_opens_whole() {
    let mut app = TestApp::read_only();
    let turns = open(&mut app, "torture-formatting");
    let text: String = blocks(&turns).filter_map(|b| if let Block::Text { text } = b { Some(text.as_str()) } else { None }).collect();
    assert!(text.contains("👩‍👩‍👧‍👦") && text.contains("Level five quote"), "{text}");
}

#[test]
fn a_generated_long_session_reads_whole_in_a_copy_of_its_own() {
    let mut app = TestApp::mutating(|root, ids| {
        ids.insert("long".into(), long_session(root, 2_000));
    });
    let shared = TestApp::read_only();
    assert_ne!(app.root, shared.root, "a mutating app works on its own copy");
    assert!(!shared.rt.state.rows().iter().any(|r| r.id.as_str() == app.id("long")));
    let turns = open(&mut app, "long");
    let prompts = turns.iter().filter(|t| matches!(t.kind, TurnKind::User { .. })).count();
    assert_eq!(prompts, 2_000);
}

/// `pump_until` runs the view's own timers: the find bar's typing pause passes and the hits arrive.
#[test]
fn pumping_waits_out_the_views_own_timers() {
    let mut app = TestApp::read_only();
    open(&mut app, "claude-edit-diff");
    crate::support::cmd(&mut app.rt, 'f');
    crate::support::type_text(&mut app.rt, "sum_two");
    app.pump_until("the find bar's hits", |rt| !rt.state.transcript_view().search().hits().is_empty());
}
