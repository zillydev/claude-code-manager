//! The card model against the `cards` scenario: every Claude and Agy tool there reads as the Tauri app's card does.

mod agy;
mod claude;

use ccm_domain::SessionId;
use ccm_domain::backend::transcript::{Block, TurnKind};

use super::{Card, Drawn, Field, Input, Names, Output, card};

/// The `cards` session `n`'s tool calls, in order, as (tool name, card).
fn cards_of(n: u32) -> Vec<(String, Card)> {
    let Some(data) = ccm_core::fake::scenario_data("cards") else { panic!("no cards scenario") };
    let Ok(id) = SessionId::new(format!("{n:08x}-5e55-4000-8000-{n:012x}")) else { panic!("a bad id") };
    let Some(t) = data.transcripts.get(&id) else { panic!("no session {n:x}") };
    let names = Names::of(&t.turns);
    t.turns
        .iter()
        .flat_map(|turn| match &turn.kind {
            TurnKind::Assistant { blocks, .. } => blocks.clone(),
            _ => Vec::new(),
        })
        .filter_map(|b| match b {
            Block::ToolCall { name, input_json, summary, result, .. } => {
                let c = card(&name, &input_json, &summary, result.as_ref(), &names);
                Some((name, c))
            }
            _ => None,
        })
        .collect()
}

/// The `nth` (from 0) card of tool `name`.
fn nth(cards: &[(String, Card)], name: &str, nth: usize) -> Card {
    let Some((_, c)) = cards.iter().filter(|(n, _)| n == name).nth(nth) else { panic!("no {name} #{nth}") };
    c.clone()
}

fn prose(c: &Card) -> &str {
    match &c.input {
        Input::Prose(md) => md,
        other => panic!("{} reads as {other:?}, not prose", c.name),
    }
}

fn json(c: &Card) -> &str {
    match &c.input {
        Input::Json(s) => s,
        other => panic!("{} reads as {other:?}, not JSON", c.name),
    }
}

fn line(c: &Card) -> &str {
    match &c.output {
        Some(Output::Line(s)) => s,
        other => panic!("{}'s result reads as {other:?}, not one line", c.name),
    }
}

fn terminal(c: &Card) -> (&str, bool) {
    match &c.output {
        Some(Output::Terminal { text, error }) => (text, *error),
        other => panic!("{}'s result reads as {other:?}, not terminal text", c.name),
    }
}

#[test]
fn every_part_a_card_draws_is_a_segment_find_searches() {
    for n in [0xe01, 0xe02] {
        for (name, c) in cards_of(n) {
            let segs = c.segments();
            if let Some(a) = &c.answer {
                assert_eq!(segs, vec![(Field::Answer, Drawn::Plain(a.text()))], "{name}");
                continue;
            }
            assert_eq!(segs.first(), Some(&(Field::Name, Drawn::Plain(format!("{}:", c.name)))), "{name}'s header name comes first");
            assert_eq!(segs.iter().filter(|(f, _)| *f == Field::Input).count(), 1, "{name} draws one input");
            assert_eq!(segs.iter().any(|(f, _)| *f == Field::Result), c.output.is_some(), "{name}'s result");
            assert_eq!(segs.iter().any(|(f, _)| *f == Field::Summary), c.own_summary, "{name}'s summary");
            for (f, d) in &segs {
                assert!(!d.source().contains('\u{1b}'), "{name}'s {f:?} draws no escapes");
            }
        }
    }
}

#[test]
fn an_mcp_tool_is_named_by_its_server_and_tool() {
    assert_eq!(super::pretty_name("mcp__deployer-prod__fetch_app_logs"), "deployer-prod · fetch_app_logs");
    assert_eq!(super::pretty_name("mcp__a__b__c"), "a · b__c");
    assert_eq!(super::pretty_name("mcp__lonely"), "mcp__lonely");
    assert_eq!(super::pretty_name("Bash"), "Bash");
}

#[test]
fn a_one_line_json_result_is_pretty_printed_and_anything_else_is_left() {
    assert_eq!(super::pretty_result(r#"{"a":[1,2]}"#), "{\n  \"a\": [\n    1,\n    2\n  ]\n}");
    assert_eq!(super::pretty_result("{\"a\":1}\nmore"), "{\"a\":1}\nmore");
    assert_eq!(super::pretty_result("{not json"), "{not json");
    assert_eq!(super::pretty_result("plain"), "plain");
}

#[test]
fn an_edit_is_rune_kits_diff_of_its_two_texts_every_unchanged_line_kept() {
    use super::LineKind::{Added as A, Context as C, Removed as R};
    let kinds = |old: &str, new: &str| {
        let input = serde_json::json!({ "file_path": "/r/a.rs", "old_string": old, "new_string": new });
        let Some(d) = super::diff::edit("Edit", &input) else { panic!("no diff") };
        d.hunks.lines.iter().map(|l| l.kind).collect::<Vec<_>>()
    };
    assert_eq!(kinds("a\nb\nc\n", "a\nx\nc\n"), [C, R, A, C]);
    assert_eq!(kinds("", "one\ntwo\n"), [A, A]);
    assert_eq!(kinds("a\nb", "b\nc"), [R, C, A]);
    // A fragment's last line has no line break to lose: one ending without and its replacement with one is no change.
    assert_eq!(kinds("x = 1", "x = 2"), [R, A]);
    assert_eq!(kinds("keep\nx = 1", "keep\nx = 1\n"), Vec::<super::LineKind>::new());
    let Some(d) = super::diff::edit("Edit", &serde_json::json!({ "old_string": "x = 1", "new_string": "x = 2" })) else {
        panic!("no diff")
    };
    let files = rune_kit::diff::parse(&d.hunks.patch);
    assert_eq!(files.len(), 1, "the view reads one file from the patch, path or none");
    assert!(files[0].hunks.iter().flat_map(|h| &h.lines).all(|l| !l.no_newline), "no `No newline` note rows");
    let big: String = (0..2000).map(|i| format!("{i}\n")).collect();
    let changed = big.replace("1000\n", "x\n").replace("1001\n", "y\n");
    let Some(d) = super::diff::edit("Write", &serde_json::json!({ "content": changed })) else { panic!("no diff") };
    assert_eq!(d.hunks.lines.len(), 2000);
    let Some(d) = super::diff::edit("Edit", &serde_json::json!({ "old_string": big, "new_string": changed })) else { panic!("no diff") };
    assert_eq!((d.hunks.lines.len(), d.hunks.removed(), d.hunks.gaps.len()), (2002, 2, 0));
}

#[test]
fn a_shell_changes_folded_rows_are_the_ones_the_diff_view_lays_out() {
    use ccm_domain::backend::transcript::{FileChange, FileChanges, Hunk};
    let hunk = |old_start: u64, old_lines: u64, lines: &[&str]| Hunk {
        old_start,
        old_lines,
        new_start: old_start,
        new_lines: lines.iter().filter(|l| !l.starts_with('-')).count() as u64,
        lines: lines.iter().map(|l| (*l).to_owned()).collect(),
    };
    let hunks = vec![
        hunk(1, 2, &[" a", "-b", "+B"]),
        hunk(3, 1, &[" c", "+d"]),
        hunk(10, 1, &["-j", "\\ No newline at end of file", "+J"]),
        hunk(20, 0, &["+t"]),
    ];
    let changes = FileChanges { files: vec![FileChange { path: "/r/a.txt".into(), created: false, hunks }], more: 0 };
    let f = &super::diff::changes(&changes).files[0];
    let at: Vec<(usize, u64)> = f.hunks.gaps.iter().map(|g| (g.at, g.len)).collect();
    assert_eq!(at, [(5, 6), (7, 10)], "touching hunks fold nothing; a pure insertion folds up to its line");
    let state = rune_kit::diff::DiffState::new(rune_kit::diff::parse(&f.hunks.patch));
    let folded = (0..=4).filter(|&g| state.hidden(0, g).is_some_and(|n| n > 0)).count();
    assert_eq!(folded, f.hunks.gaps.len(), "rune-kit folds the same runs");
    let rows = f.hunks.rows_text();
    assert_eq!(rows[5..8], ["6 unchanged lines", "j", "J"]);
    assert_eq!(rows.len(), f.hunks.rows());
}
