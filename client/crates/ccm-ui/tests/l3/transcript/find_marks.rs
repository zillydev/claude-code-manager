//! Highlights on every piece find counts, past the one its active match opens: an answered question's bubble (its
//! header, options and preview), a collapsed `∴` line and a long peer message's one-line preview; a system line's text
//! after its time; and a reply whose wide table is split out to scroll on its own.

use ccm_domain::backend::transcript::{Block, PeerKind, Turn, TurnKind};

use super::find::{count, find, marks, window};
use super::{reply, turn, user};
use crate::session_rows::ns;
use crate::support::{data, elements, settle, sid};

/// Each painted match under `path` (part of an element path), as the words it covers.
fn painted(rt: &rune::Runtime<ccm_ui::State>, path: &str) -> Vec<String> {
    marks(rt).into_iter().filter(|(p, _)| p.contains(path)).map(|(_, w)| w).collect()
}

/// `cards`' Claude reply asking its questions, and the prompt before it.
fn questions() -> Vec<Turn> {
    let d = data("cards");
    let Some(t) = d.transcripts.get(&sid(&ns(0xe01))) else { panic!("no cards session") };
    let asks = |turn: &Turn| matches!(&turn.kind, TurnKind::Assistant { blocks, .. } if blocks.iter().any(|b| matches!(b, Block::ToolCall { name, .. } if name == "AskUserQuestion")));
    let Some(at) = t.turns.iter().position(asks) else { panic!("no questions") };
    t.turns[at - 1..=at].to_vec()
}

#[test]
fn an_answered_questions_bubble_paints_its_header_options_and_preview() {
    let mut rt = window(questions());
    find(&mut rt, "due dates");
    assert_eq!(count(&rt), (1, 1));
    assert_eq!(painted(&rt, "ask-answer"), ["Due dates"], "a picked option of the bubble");
    find(&mut rt, "pick any");
    assert_eq!(painted(&rt, "ask-answer"), ["PICK ANY"], "the header as drawn, in capitals");
    find(&mut rt, "INTEGER");
    assert_eq!(painted(&rt, "preview"), ["INTEGER"], "a picked option's preview");
}

fn thinking(text: &str) -> Block {
    Block::Thinking { text: text.into(), summarized: true }
}

#[test]
fn a_collapsed_reasoning_line_paints_a_match_on_its_first_line() {
    let blocks = vec![
        thinking("**Weigh** the alpha move\n\nthen the rest."),
        thinking("Then alpha again\n\nand more."),
        Block::Text { text: "Done.".into() },
    ];
    let mut rt = window(vec![user("u1", "Think."), turn("a1", TurnKind::Assistant { model: None, effort: None, blocks })]);
    find(&mut rt, "alpha");
    assert_eq!(count(&rt), (1, 2));
    let collapsed: Vec<String> =
        marks(&rt).into_iter().filter(|(p, _)| p.contains("/b1/") && p.contains("summary")).map(|(_, w)| w).collect();
    assert_eq!(collapsed, ["alpha"], "the second line stays shut, its match painted on the line it shows");
}

fn peer(uuid: &str, text: &str) -> Turn {
    let kind = TurnKind::PeerMessage { kind: PeerKind::Teammate, from: "ana".into(), color: None, tag: None, text: text.into() };
    turn(uuid, kind)
}

#[test]
fn a_long_peer_messages_preview_paints_a_match_on_its_first_line() {
    let turns = vec![peer("p1", "alpha leads the first\nand a second line."), peer("p2", "alpha leads this one too\nwith more under it.")];
    let mut rt = window(turns);
    find(&mut rt, "alpha");
    assert_eq!(count(&rt), (1, 2));
    assert_eq!(painted(&rt, "turn:p2"), ["alpha"], "the shut message's preview");
}

#[test]
fn a_system_lines_match_is_painted_past_its_time() {
    let mut rt = window(vec![user("u1", "Go."), turn("s1", TurnKind::System { text: "  Ran the alpha check.".into() })]);
    find(&mut rt, "alpha check");
    assert_eq!(count(&rt), (1, 1));
    assert_eq!(painted(&rt, "turn:s1"), ["alpha check"]);
}

#[test]
fn a_split_out_wide_tables_matches_land_on_their_own_run() {
    let cols = 24;
    let row = |f: &dyn Fn(usize) -> String| (0..cols).map(f).collect::<Vec<_>>().join(" | ");
    let head = row(&|c| format!("Column {c}"));
    let rule = row(&|_| "---".to_owned());
    let cells = row(&|c| if c == 1 { "alpha cell".to_owned() } else { format!("r{c}") });
    let says = format!("An alpha before.\n\n| {head} |\n| {rule} |\n| {cells} |\n\nAn alpha after.");
    let mut rt = window(vec![user("u1", "Table."), reply("a1", &says)]);
    find(&mut rt, "alpha");
    assert_eq!(count(&rt), (1, 3));
    let runs: Vec<(String, String)> = marks(&rt).into_iter().filter(|(p, _)| p.contains("turn:a1")).collect();
    let words: Vec<&str> = runs.iter().map(|(_, w)| w.as_str()).collect();
    assert_eq!(words, ["alpha", "alpha", "alpha"], "{runs:?}");
    assert!(runs[1].0.contains("run-1") && runs[1].0.contains("table-scroll"), "the cell's in the split-out table: {runs:?}");
    assert!(runs[2].0.contains("run-2"), "the last after it: {runs:?}");
}

/// A subagent's message names its sender by its Agent call's description (`PeerMessage.tsx`), and find matches the
/// name drawn, not the raw id.
#[test]
fn a_subagents_message_is_named_by_its_agent_call_and_found_by_that_name() {
    let (_b, mut rt) = super::opened(data("cards"), &ns(0xe01), ccm_ui::tokens::WINDOW);
    let tv = rt.state.transcript_view();
    let subagent = |t: &Turn| matches!(t.kind, TurnKind::PeerMessage { kind: PeerKind::Subagent, .. });
    let Some(row) = tv.rows().iter().find(|r| subagent(&tv.turns()[r.turn])) else { panic!("no subagent message") };
    let (key, at) = (row.key.clone(), row.turn);
    let to = key.clone();
    rt.update(move |_, tx| tx.scroll_key_to(to.clone(), ccm_ui::tokens::transcript::JUMP_TOP));
    settle(&mut rt);
    let texts = elements(&rt).texts_under(&key).into_iter().map(str::to_owned).collect::<Vec<_>>();
    assert!(texts.iter().any(|t| t == "← Audit the cache"), "named by what its Agent call was for: {texts:?}");

    find(&mut rt, "Audit the cache");
    let hits = rt.state.transcript_view().search().hits().iter().filter(|h| h.turn == at).count();
    assert_eq!(hits, 1, "the drawn name matches");
    find(&mut rt, "a1b2c3");
    assert!(rt.state.transcript_view().search().hits().iter().all(|h| h.turn != at), "the raw id is not drawn");
}
