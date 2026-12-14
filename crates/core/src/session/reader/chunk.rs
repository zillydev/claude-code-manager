//! Split a range into consecutive pieces that each fit a reader's context.

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use super::view::{unit_texts, Opts};
use super::{chars_for, fmt_tok, tok, Doc, Slice, Unit};

pub const DEFAULT_TARGET: usize = 50_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    /// Addresses that `read --from … --to …` takes to print exactly this chunk.
    pub from: String,
    pub to: String,
    pub chars: usize,
    pub first_turn: usize,
    pub last_turn: usize,
    pub first_ts: Option<DateTime<Utc>>,
    pub last_ts: Option<DateTime<Utc>>,
}

/// Chunks of at most `target` tokens at `o.detail`, cut between turns. Only a turn larger than
/// the target is cut inside, between tool calls.
pub fn plan(doc: &Doc, slices: &[Slice], o: &Opts, target: usize) -> Vec<Chunk> {
    let units = doc.units(slices);
    let sizes: Vec<usize> = unit_texts(doc, &units, o).iter().map(|t| t.chars().count()).collect();
    let limit = chars_for(target.max(1));
    // Filling every chunk to the target leaves the last reader a sliver, so aim for equal shares.
    let total: usize = sizes.iter().sum();
    let even = total.div_ceil(total.div_ceil(limit).max(1));
    let limit = limit.min(even + even / 10);

    let mut bounds: Vec<(usize, usize)> = Vec::new();
    let mut start = 0usize;
    let mut used = 0usize;
    let mut i = 0usize;
    while i < units.len() {
        let turn_end = (i..units.len()).find(|j| units[*j].turn != units[i].turn).unwrap_or(units.len());
        let at_turn_start = i == 0 || units[i - 1].turn != units[i].turn;
        let turn_size: usize = sizes[i..turn_end].iter().sum();
        if at_turn_start && used + turn_size <= limit {
            used += turn_size;
            i = turn_end;
            continue;
        }
        if at_turn_start && i > start && (turn_size <= limit || used >= limit / 2) {
            bounds.push((start, i));
            start = i;
            used = 0;
            continue;
        }
        if used + sizes[i] > limit && i > start {
            bounds.push((start, i));
            start = i;
            used = 0;
        }
        used += sizes[i];
        i += 1;
    }
    if start < units.len() {
        bounds.push((start, units.len()));
    }

    bounds
        .into_iter()
        .map(|(a, b)| {
            let (first, last): (&Unit, &Unit) = (&units[a], &units[b - 1]);
            let stamps = || (first.turn..=last.turn).filter_map(|t| doc.turns[t].ts);
            Chunk {
                from: doc.unit_start(first),
                to: doc.unit_end(last),
                chars: sizes[a..b].iter().sum(),
                first_turn: doc.turns[first.turn].n,
                last_turn: doc.turns[last.turn].n,
                first_ts: stamps().next(),
                last_ts: stamps().next_back(),
            }
        })
        .collect()
}

pub fn text(chunks: &[Chunk], o: &Opts) -> String {
    if chunks.is_empty() {
        return "nothing to read in this range\n".to_string();
    }
    let of = chunks.len();
    let mut out = String::new();
    for (i, c) in chunks.iter().enumerate() {
        out.push_str(&format!(
            "{}/{of}  #{}–#{}  {} → {}  {}\n",
            i + 1,
            c.first_turn,
            c.last_turn,
            c.from,
            c.to,
            fmt_tok(c.chars)
        ));
    }
    out.push_str(&format!(
        "read one with: {} read {} --from <from> --to <to> --detail {} -o <file>\n",
        o.cmd,
        o.session,
        o.detail.name()
    ));
    out
}

pub fn json(doc: &Doc, chunks: &[Chunk], o: &Opts) -> Value {
    let of = chunks.len();
    json!({
        "session": doc.session_id,
        "provider": doc.provider.as_str(),
        "title": doc.title,
        "detail": o.detail.name(),
        "chunks": chunks.iter().enumerate().map(|(i, c)| json!({
            "i": i + 1,
            "of": of,
            "from": c.from,
            "to": c.to,
            "tokens": tok(c.chars),
            "first_turn": c.first_turn,
            "last_turn": c.last_turn,
            "first_ts": c.first_ts,
            "last_ts": c.last_ts,
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::super::testkit::*;
    use super::super::view::{read, Detail, Zone, DEFAULT_CAP};
    use super::*;
    use proptest::prelude::*;

    fn opts() -> Opts {
        Opts { detail: Detail::Calls, cap: DEFAULT_CAP, budget: None, zone: Zone::Utc, cmd: "ccm session".into(), session: "S".into() }
    }

    /// `shape[i]` is how many tool calls the i-th reply makes; every reply follows a prompt.
    fn doc_of(shape: &[usize]) -> Doc {
        let mut l = Lines::new();
        let mut t = 0usize;
        for (i, calls) in shape.iter().enumerate() {
            l.user(&format!("{:x}a", i + 16), &format!("prompt {i} {}", "p".repeat(i % 7 * 20)));
            for c in 0..*calls {
                let tid = format!("t{t}");
                t += 1;
                l.assistant(
                    &format!("{:x}{:x}b", i + 16, c + 16),
                    if c % 2 == 0 { "thinking out loud about the next step" } else { "" },
                    &[(tid.as_str(), "Bash", serde_json::json!({ "command": format!("echo step {c} of reply {i}") }))],
                );
                l.result(&format!("{:x}{:x}c", i + 16, c + 16), &tid, "done", false);
            }
            l.assistant(&format!("{:x}d", i + 16), &format!("reply {i} finished"), &[]);
        }
        l.doc()
    }

    fn reread(doc: &Doc, chunks: &[Chunk]) -> String {
        chunks
            .iter()
            .map(|c| {
                let from = doc.resolve(&c.from).unwrap();
                let to = doc.resolve(&c.to).unwrap();
                read(doc, &doc.slices(Some(from), Some(to)).unwrap(), Some(to), &opts())
            })
            .collect()
    }

    /// The read with the header of a turn that a chunk resumes mid-way removed, so chunked and whole reads compare.
    fn without_resumed_headers(s: &str) -> String {
        s.lines().filter(|l| !(l.starts_with("── #") && l.contains(" · from call "))).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn a_turn_that_fits_is_never_split() {
        let doc = doc_of(&[2, 2, 2, 2]);
        let all = doc.slices(None, None).unwrap();
        let chunks = plan(&doc, &all, &opts(), 80);
        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|c| !c.from.contains('.') && !c.to.contains('.')), "{chunks:?}");
    }

    #[test]
    fn a_range_just_over_the_target_splits_evenly() {
        let doc = doc_of(&[2, 2, 2, 2, 2, 2]);
        let all = doc.slices(None, None).unwrap();
        let total = plan(&doc, &all, &opts(), 1_000_000)[0].chars;
        let chunks = plan(&doc, &all, &opts(), tok(total) * 9 / 10);
        assert_eq!(chunks.len(), 2, "{chunks:?}");
        assert!(chunks.iter().all(|c| c.chars * 3 >= total), "{chunks:?}");
    }

    #[test]
    fn a_turn_larger_than_the_target_is_cut_between_calls() {
        let doc = doc_of(&[40]);
        let all = doc.slices(None, None).unwrap();
        let chunks = plan(&doc, &all, &opts(), 150);
        assert!(chunks.len() > 2);
        assert!(chunks[1].from.contains('.'), "{chunks:?}");
        assert!(chunks.iter().all(|c| tok(c.chars) <= 150), "{chunks:?}");
    }

    #[test]
    fn the_plan_prints_what_read_takes() {
        let doc = sample();
        let chunks = plan(&doc, &doc.slices(None, None).unwrap(), &opts(), 40);
        insta::assert_snapshot!(text(&chunks, &opts()), @r"
        1/5  #1–#1  a1a1a1a1 → a1a1a1a1  ~14 tok
        2/5  #2–#2  b1b1b1b1 → b1b1b1b1.1  ~37 tok
        3/5  #2–#2  b1b1b1b1.2 → b1b1b1b1.2  ~13 tok
        4/5  #2–#2  b1b1b1b1.3 → b1b1b1b1  ~32 tok
        5/5  #3–#4  a2a2a2a2 → b5b5b5b5  ~30 tok
        read one with: ccm session read S --from <from> --to <to> --detail calls -o <file>
        ");
        assert_eq!(json(&doc, &chunks, &opts())["chunks"][2]["from"], "b1b1b1b1.2");
    }

    proptest! {
        #[test]
        fn chunks_cover_the_range_once_and_in_order(
            shape in proptest::collection::vec(0usize..9, 1..7),
            target in 20usize..400,
        ) {
            let doc = doc_of(&shape);
            let all = doc.slices(None, None).unwrap();
            let chunks = plan(&doc, &all, &opts(), target);
            let whole = read(&doc, &all, None, &opts());
            prop_assert_eq!(without_resumed_headers(&reread(&doc, &chunks)), without_resumed_headers(&whole));
            for pair in chunks.windows(2) {
                prop_assert!(pair[0].last_turn <= pair[1].first_turn);
            }
        }
    }
}
