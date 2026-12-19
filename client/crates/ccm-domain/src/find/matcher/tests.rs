use super::*;
use crate::backend::transcript::{Block, PeerKind, ToolResult, Turn, TurnKind};

fn opts(case_sensitive: bool, whole_word: bool, regex: bool) -> FindOpts {
    FindOpts { case_sensitive, whole_word, regex }
}

fn matcher(query: &str, o: FindOpts) -> Matcher {
    Matcher::compile(query, o).unwrap_or_else(|e| panic!("{query:?} compiles: {e}"))
}

fn spans(query: &str, o: FindOpts, text: &str) -> Vec<(usize, usize)> {
    matcher(query, o).find(text).into_iter().map(|s| (s.start, s.end)).collect()
}

const PLAIN: FindOpts = FindOpts { case_sensitive: false, whole_word: false, regex: false };

#[test]
fn literal_matching_is_case_insensitive_by_default() {
    assert_eq!(spans("foo", PLAIN, "FOO foo Foo").len(), 3);
    assert_eq!(spans("foo", opts(true, false, false), "FOO foo Foo"), [(4, 7)]);
    assert_eq!(spans("straße", PLAIN, "STRASSE Straße"), [(8, 15)], "Unicode simple case folding, byte offsets");
}

#[test]
fn literal_mode_escapes_metacharacters() {
    assert_eq!(spans("a.b", PLAIN, "axb a.b"), [(4, 7)]);
    assert_eq!(spans("(x)|[y]", PLAIN, "x (x)|[y]"), [(2, 9)]);
}

#[test]
fn whole_word_uses_ascii_boundaries() {
    assert_eq!(spans("cat", opts(false, true, false), "cat category a cat. concat"), [(0, 3), (15, 18)]);
    assert_eq!(spans("cat", opts(false, true, false), "écat cat_"), [(2, 5)], "é is not an ASCII word character");
    assert_eq!(spans("a|b", opts(false, true, true), "ab a b"), [(3, 4), (5, 6)], "the alternation is grouped");
}

#[test]
fn regex_mode_and_its_errors() {
    assert_eq!(spans("f.o", opts(false, false, true), "foo fao fxo").len(), 3);
    for bad in ["(", "[a-", "a{2,1}", "(?<=a)b"] {
        let err = Matcher::compile(bad, opts(false, false, true)).err().unwrap_or_else(|| panic!("{bad:?} is invalid"));
        assert!(!err.is_empty() && !err.contains('\n'), "{bad:?}: one line, got {err:?}");
    }
    assert_eq!(Matcher::compile("(", opts(false, false, true)).err().as_deref(), Some("unclosed group"));
}

#[test]
fn zero_width_matches_are_skipped() {
    assert_eq!(spans("a*", opts(false, false, true), "aaa bbb"), [(0, 3)]);
    assert_eq!(spans(r"\b", opts(false, false, true), "a b"), []);
    assert_eq!(spans("^", opts(false, true, true), "word"), []);
}

#[test]
fn an_empty_query_matches_nothing() {
    assert_eq!(spans("", PLAIN, "anything"), []);
    assert_eq!(spans("", opts(true, true, true), ""), []);
}

#[test]
fn spans_ascend_and_the_matcher_is_reusable() {
    let m = matcher("x", PLAIN);
    assert_eq!(m.find("x_x_x").iter().map(|s| s.start).collect::<Vec<_>>(), [0, 2, 4]);
    assert_eq!(m.find("ab x").len(), 1);
    assert_eq!(m.find("x").len(), 1);
}

#[test]
fn spans_are_capped() {
    let text = "a".repeat(MAX_SPANS + 10);
    assert_eq!(matcher("a", PLAIN).find(&text).len(), MAX_SPANS);
}

pub(super) fn turn(kind: TurnKind) -> Turn {
    Turn {
        uuid: String::new(),
        uuids: Vec::new(),
        sent_as: None,
        merged_uuids: Vec::new(),
        message_ids: Vec::new(),
        fork_uuid: None,
        at_ms: None,
        kind,
    }
}

pub(super) fn tool(name: &str, summary: &str, input: &str, result: Option<&str>) -> Block {
    Block::ToolCall {
        id: String::new(),
        name: name.to_string(),
        input_json: input.to_string(),
        summary: summary.to_string(),
        result: result.map(|text| ToolResult::text("", text, false)),
        context_tokens: None,
    }
}

fn sample() -> Vec<Turn> {
    let s = String::from;
    vec![
        turn(TurnKind::User { text: s("find the bug"), images: Vec::new() }),
        turn(TurnKind::Assistant {
            model: None,
            effort: None,
            fast: None,
            context_tokens: None,
            block_times: Vec::new(),
            blocks: vec![
                Block::thinking(s("a bug?")),
                tool("bug-tool", "bug summary", r#"{"q":"bug"}"#, Some("bug bug")),
                Block::Text { text: s("fixed the bug") },
            ],
        }),
        turn(TurnKind::Command { command: s("/bug"), output: Some(s("no bug")) }),
        turn(TurnKind::Interrupted),
        turn(TurnKind::PeerMessage { kind: PeerKind::Subagent, from: s("bug-bot"), color: None, tag: None, text: s("bug report") }),
        turn(TurnKind::Compaction { messages_before: 3, summary: Some(s("bugs")) }),
    ]
}

fn ids(matches: &[FindMatch]) -> Vec<String> {
    matches.iter().map(|m| format!("{}@{}", m.seg_id(), m.span.start)).collect()
}

#[test]
fn transcript_matches_in_document_order() {
    let all = transcript_matches(&sample(), &matcher("bug", PLAIN), FindScope { tools: true, hide_tool_calls: false });
    let expected = [
        "0:-:user-text@9",
        "1:0:thinking@2",
        "1:1:tool-name@0",
        "1:1:tool-summary@0",
        "1:1:tool-input@6",
        "1:1:tool-result@0",
        "1:1:tool-result@4",
        "1:2:assistant-text@10",
        "2:-:command@1",
        "2:-:command-output@3",
        "4:-:peer-from@0",
        "4:-:peer-body@0",
        "5:-:summary@0",
    ];
    assert_eq!(ids(&all), expected);
    assert!(all.is_sorted(), "generation order is document order");
}

#[test]
fn tool_bodies_need_the_tools_toggle_and_hidden_tool_calls_drop_out() {
    let m = matcher("bug", PLAIN);
    let off = ids(&transcript_matches(&sample(), &m, FindScope::default()));
    assert!(off.contains(&"1:1:tool-name@0".to_string()) && off.contains(&"4:-:peer-body@0".to_string()));
    assert!(!off.iter().any(|id| id.contains("tool-summary") || id.contains("tool-input") || id.contains("tool-result")));
    let hidden = ids(&transcript_matches(&sample(), &m, FindScope { tools: true, hide_tool_calls: true }));
    assert!(!hidden.iter().any(|id| id.contains(":tool-")), "{hidden:?}");
    assert_eq!(hidden.len(), 8);
}

#[test]
fn every_drawn_text_field_is_searched() {
    let s = || String::from("hit");
    let turns = vec![
        turn(TurnKind::Assistant {
            model: None,
            effort: None,
            fast: None,
            context_tokens: None,
            block_times: Vec::new(),
            blocks: vec![Block::Narration { text: s() }],
        }),
        turn(TurnKind::Bash { command: s(), output: Some(s()), stderr: Some(s()) }),
        turn(TurnKind::System { text: s() }),
        turn(TurnKind::TaskNotification { text: s(), status: Some(s()), summary: Some(s()) }),
        turn(TurnKind::ApiError { text: s() }),
    ];
    let all = transcript_matches(&turns, &matcher("hit", PLAIN), FindScope::default());
    let expected = [
        "0:0:narration@0",
        "1:-:command@0",
        "1:-:command-output@0",
        "1:-:stderr@0",
        "2:-:system@0",
        "3:-:task-summary@0",
        "3:-:task-text@0",
        "4:-:api-error@0",
    ];
    assert_eq!(ids(&all), expected);
}

#[test]
fn transcript_matches_are_capped_in_total() {
    let text = "a".repeat(MAX_SPANS / 2 + 1);
    let turns = vec![turn(TurnKind::User { text: text.clone(), images: Vec::new() }), turn(TurnKind::System { text })];
    let all = transcript_matches(&turns, &matcher("a", PLAIN), FindScope::default());
    assert_eq!(all.len(), MAX_SPANS);
    assert_eq!(all.last().map(|m| m.turn), Some(1));
}

#[test]
fn seg_ids_round_trip() {
    for (turn, block, field) in [(0, None, SegField::UserText), (12, Some(3), SegField::ToolInput), (4, None, SegField::PeerBody)] {
        assert_eq!(parse_seg_id(&seg_id(turn, block, field)), Some((turn, block, field)));
    }
    assert_eq!(seg_id(4, Some(2), SegField::ToolInput), "4:2:tool-input");
    for bad in ["", "1", "1:-", "x:-:user-text", "1:x:user-text", "1:-:nope", "1:-:user-text:extra"] {
        assert_eq!(parse_seg_id(bad), None, "{bad:?}");
    }
}

fn at(turn: usize, start: usize) -> FindMatch {
    FindMatch { turn, block: None, field: SegField::UserText, span: Span { start, end: start + 3 } }
}

#[test]
fn the_bar_starts_in_the_opened_turn_or_after_it() {
    assert_eq!(start_match_index(&[at(1, 0), at(4, 10), at(4, 50), at(9, 0)], 4), 1);
    assert_eq!(start_match_index(&[at(1, 0), at(6, 0), at(9, 0)], 4), 1, "falls forward");
    assert_eq!(start_match_index(&[at(1, 0), at(2, 0)], 4), 1, "falls back to the last");
    assert_eq!(start_match_index::<FindMatch>(&[], 4), 0);
}

#[test]
fn a_seeded_term_matches_literally_whatever_the_toggles() {
    assert_eq!(seed_query("scroll.bug (x)", PLAIN), "scroll.bug (x)");
    let regex_on = opts(false, false, true);
    let m = matcher(&seed_query("scroll.bug (x)", regex_on), regex_on);
    assert_eq!(m.find("scroll.bug (x)").len(), 1);
    assert!(m.find("scrollXbug (x)").is_empty());
}

#[test]
fn the_active_match_after_a_search() {
    let all = [at(1, 0), at(4, 0), at(9, 0)];
    assert_eq!(active_index_after_search(0, &all, true, Some(9)), 2, "a requested start turn wins");
    assert_eq!(active_index_after_search(2, &all, true, None), 0, "a fresh query starts over");
    assert_eq!(active_index_after_search(1, &all, false, None), 1, "otherwise keeps its place");
    assert_eq!(active_index_after_search(7, &all, false, None), 2, "clamped");
    assert_eq!(active_index_after_search::<FindMatch>(3, &[], false, None), 0);
}
