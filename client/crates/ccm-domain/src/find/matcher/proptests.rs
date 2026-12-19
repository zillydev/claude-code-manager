use proptest::prelude::*;

use super::tests::{tool, turn};
use super::*;
use crate::backend::transcript::{Block, PeerKind, TurnKind};

fn any_opts() -> impl Strategy<Value = FindOpts> {
    (any::<bool>(), any::<bool>(), any::<bool>()).prop_map(|(case_sensitive, whole_word, regex)| FindOpts {
        case_sensitive,
        whole_word,
        regex,
    })
}

/// Text dense in matches: a few ASCII letters in both cases, separators, multi-byte letters and an emoji.
fn haystack() -> impl Strategy<Value = String> {
    "[abAB _.é€😀ß]{0,40}"
}

/// Literal queries and regex fragments, some of them invalid patterns.
fn query() -> impl Strategy<Value = String> {
    prop_oneof!["[abAB_.é]{0,4}", "[abé.*+?()|\\[\\]\\\\ ]{0,6}"]
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Leftmost, non-overlapping occurrences of `needle` in `hay`, ASCII case folded.
fn naive_scan(hay: &str, needle: &str) -> Vec<Span> {
    let (hay, needle) = (hay.to_ascii_lowercase(), needle.to_ascii_lowercase());
    let mut out = Vec::new();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if hay[i..].starts_with(&needle) {
            out.push(Span { start: i, end: i + needle.len() });
            i += needle.len();
        } else {
            i += 1;
        }
    }
    out
}

fn assert_well_formed(text: &str, spans: &[Span]) -> Result<(), TestCaseError> {
    for pair in spans.windows(2) {
        prop_assert!(pair[0].end <= pair[1].start, "sorted and non-overlapping: {:?}", pair);
    }
    for s in spans {
        prop_assert!(s.start < s.end && s.end <= text.len(), "non-empty and in range: {:?}", s);
        prop_assert!(text.is_char_boundary(s.start) && text.is_char_boundary(s.end), "on char boundaries: {:?}", s);
    }
    Ok(())
}

fn block() -> impl Strategy<Value = Block> {
    prop_oneof![
        haystack().prop_map(|text| Block::Text { text }),
        haystack().prop_map(Block::thinking),
        haystack().prop_map(|text| Block::Narration { text }),
        (haystack(), haystack(), haystack(), prop::option::of(haystack())).prop_map(|(n, s, i, r)| tool(&n, &s, &i, r.as_deref())),
    ]
}

fn any_turn() -> impl Strategy<Value = crate::backend::transcript::Turn> {
    prop_oneof![
        haystack().prop_map(|text| turn(TurnKind::User { text, images: Vec::new() })),
        prop::collection::vec(block(), 0..4).prop_map(|blocks| turn(TurnKind::Assistant {
            model: None,
            effort: None,
            fast: None,
            context_tokens: None,
            block_times: Vec::new(),
            blocks
        })),
        (haystack(), prop::option::of(haystack()), prop::option::of(haystack()))
            .prop_map(|(command, output, stderr)| turn(TurnKind::Bash { command, output, stderr })),
        (haystack(), haystack()).prop_map(|(from, text)| turn(TurnKind::PeerMessage {
            kind: PeerKind::Session,
            from,
            color: None,
            tag: None,
            text
        })),
        haystack().prop_map(|text| turn(TurnKind::System { text })),
        prop::option::of(haystack()).prop_map(|summary| turn(TurnKind::Compaction { messages_before: 0, summary })),
        Just(turn(TurnKind::Interrupted)),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(160))]

    #[test]
    fn literal_case_insensitive_matches_a_naive_scan(hay in "[abAB .]{0,40}", needle in "[abAB.]{1,3}") {
        let m = Matcher::compile(&needle, FindOpts::default()).unwrap_or_else(|e| panic!("{e}"));
        prop_assert_eq!(m.find(&hay), naive_scan(&hay, &needle));
    }

    #[test]
    fn spans_are_sorted_disjoint_non_empty_and_on_char_boundaries(text in haystack(), q in query(), opts in any_opts()) {
        if let Ok(m) = Matcher::compile(&q, opts) {
            let spans = m.find(&text);
            assert_well_formed(&text, &spans)?;
            prop_assert!(!q.is_empty() || spans.is_empty(), "the empty query matches nothing");
        }
    }

    #[test]
    fn whole_word_spans_are_bounded_by_non_word_chars(text in haystack(), q in "[abAB_]{1,3}", regex in any::<bool>()) {
        let m = Matcher::compile(&q, FindOpts { case_sensitive: false, whole_word: true, regex })
            .unwrap_or_else(|e| panic!("{e}"));
        let spans = m.find(&text);
        assert_well_formed(&text, &spans)?;
        let bytes = text.as_bytes();
        for s in &spans {
            prop_assert!(s.start == 0 || !is_word(bytes[s.start - 1]), "{:?} in {:?}", s, text);
            prop_assert!(s.end == bytes.len() || !is_word(bytes[s.end]), "{:?} in {:?}", s, text);
        }
    }

    #[test]
    fn transcript_matches_are_ordered_addressable_and_complete(
        turns in prop::collection::vec(any_turn(), 0..6),
        q in "[abé.]{1,2}",
        opts in any_opts(),
        tools in any::<bool>(),
        hide_tool_calls in any::<bool>(),
        prev in 0..20usize,
        fresh in any::<bool>(),
        start_turn in prop::option::of(0..8usize),
    ) {
        let Ok(m) = Matcher::compile(&q, opts) else { return Ok(()) };
        let scope = FindScope { tools, hide_tool_calls };
        let all = transcript_matches(&turns, &m, scope);
        prop_assert!(all.is_sorted(), "document order");
        for pair in all.windows(2) {
            prop_assert!(pair[0] != pair[1]);
        }
        for hit in &all {
            prop_assert_eq!(parse_seg_id(&hit.seg_id()), Some((hit.turn, hit.block, hit.field)));
            let gated = matches!(hit.field, SegField::ToolSummary | SegField::ToolInput | SegField::ToolResult);
            prop_assert!(tools || !gated, "a tool body without the tools toggle: {:?}", hit);
            prop_assert!(!hide_tool_calls || hit.field != SegField::ToolName);
        }
        let per_turn: usize = (0..turns.len())
            .map(|i| transcript_matches(&turns[i..=i], &m, scope).len())
            .sum();
        prop_assert_eq!(all.len(), per_turn, "each turn is searched independently");
        let active = active_index_after_search(prev, &all, fresh, start_turn);
        prop_assert!(active < all.len().max(1));
        if let Some(t) = start_turn {
            prop_assert!(all.get(active).is_none_or(|hit| hit.turn >= t || all.iter().all(|h| h.turn < t)));
        }
    }
}
