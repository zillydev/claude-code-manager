//! `sessions pack`: a view of the scope written as reader-sized files, with the plan a workflow follows.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use rusqlite::Connection;
use serde_json::{json, Value};

use claude_code_manager_core::session::reader::view::{self, Detail, Opts};
use claude_code_manager_core::session::reader::{chars_for, fmt_tok, tok, Doc, Kind, Slice};

use crate::find::{open, slices};
use crate::out::{plural, Entry, Zone};
use crate::scope::{self, InScope};

/// What a pack holds of each session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// What `sessions prompts` prints.
    Prompts,
    /// Each prompt, and each reply's tools, size and closing text.
    Outline,
    /// The conversation at a level of detail.
    Read(Detail),
}

impl View {
    pub fn parse(view: &str, detail: &str) -> Result<View> {
        Ok(match view {
            "prompts" => View::Prompts,
            "outline" => View::Outline,
            "read" => View::Read(Detail::parse(detail)?),
            other => bail!("--view must be prompts, outline or read, got '{other}'"),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            View::Prompts => "prompts",
            View::Outline => "outline",
            View::Read(_) => "read",
        }
    }
}

/// The smallest thing a chunk is cut at: one prompt with what follows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    /// `<sid>/<n>` of the turn it starts at.
    pub cursor: String,
    pub prompts: usize,
}

/// One session's pieces, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub sid: String,
    pub pieces: Vec<Piece>,
}

/// The prompts view as blocks: one piece per prompt or answer.
pub fn prompt_blocks(entries: Vec<Entry>) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    for e in entries {
        let (sid, rest) = e.cursor.split_once('/').unwrap_or((e.cursor.as_str(), ""));
        // An answer's cursor names its call and question: `<sid>/<n>.<k>.<q>`.
        let piece = Piece { prompts: usize::from(!rest.contains('.')), cursor: e.cursor.clone(), text: e.text };
        match blocks.last_mut() {
            Some(b) if b.sid == sid => b.pieces.push(piece),
            _ => blocks.push(Block { sid: sid.to_string(), pieces: vec![piece] }),
        }
    }
    blocks
}

fn render(doc: &Doc, session: &InScope, own: &[Slice], view: View, zone: view::Zone, cmd: &str) -> Block {
    let o = Opts {
        detail: match view {
            View::Read(detail) => detail,
            _ => Detail::Calls,
        },
        cap: view::DEFAULT_CAP,
        budget: None,
        zone,
        cmd: cmd.to_string(),
        session: session.sid.clone(),
    };
    let prompt = |s: &Slice| {
        let turn = &doc.turns[s.turn];
        turn.kind.is_user_side() && turn.kind != Kind::Interrupt
    };
    let mut starts: Vec<usize> = (0..own.len()).filter(|i| *i == 0 || prompt(&own[*i])).collect();
    starts.push(own.len());
    let stamps = || own.iter().filter_map(|s| doc.turns[s.turn].ts);
    let day = |t: Option<chrono::DateTime<chrono::Utc>>| match zone {
        view::Zone::Utc => t.map(|t| t.format("%m-%d").to_string()),
        view::Zone::Local => t.map(|t| t.with_timezone(&chrono::Local).format("%m-%d").to_string()),
    };
    let prompts = own.iter().filter(|s| prompt(s)).count();
    let header = format!(
        "══ {} · {} · {} · {} → {} · {}\n",
        session.sid,
        session.provider,
        session.label.as_deref().unwrap_or("-"),
        day(stamps().min()).unwrap_or_default(),
        day(stamps().max()).unwrap_or_default(),
        plural(prompts, "prompt", "prompts")
    );
    let mut pieces: Vec<Piece> = Vec::new();
    let mut segment = 0usize;
    for w in starts.windows(2) {
        let part = &own[w[0]..w[1]];
        let first = &doc.turns[part[0].turn];
        let mut text = match view {
            View::Outline => view::outline(doc, part, None, view::DEFAULT_PREVIEW, &o),
            _ => view::read(doc, part, None, &o),
        };
        // `outline` names the segment at the top of whatever it is given; once per segment is enough.
        if text.starts_with("── segment ") && first.segment == segment {
            text = text.split_once('\n').map_or(String::new(), |(_, rest)| rest.to_string());
        }
        segment = first.segment;
        if pieces.is_empty() {
            text.insert_str(0, &header);
        }
        pieces.push(Piece { text, cursor: format!("{}/{}", session.sid, first.n), prompts: part.iter().filter(|s| prompt(s)).count() });
    }
    if let Some(last) = pieces.last_mut() {
        if !last.text.ends_with("\n\n") {
            last.text.push('\n');
        }
    }
    Block { sid: session.sid.clone(), pieces }
}

/// The outline or read view as blocks: each session rendered, cut at its prompts. Returns the
/// blocks, oldest session first, and how many sessions could not be rendered. `cmd` starts the commands they name.
pub fn rendered_blocks(conn: &Connection, view: View, copies: bool, zone: Zone, cmd: &str) -> Result<(Vec<Block>, usize)> {
    let zone = match zone {
        Zone::Local => view::Zone::Local,
        Zone::Utc => view::Zone::Utc,
    };
    let mut work: Vec<(InScope, Vec<(usize, bool)>)> = Vec::new();
    for session in scope::sessions_in_scope(conn)? {
        let window = scope::turns_in_window(conn, session.key)?;
        work.push((session, window));
    }
    let rendered: Vec<Option<Block>> = work
        .into_par_iter()
        .map(|(session, window)| {
            let doc = open(&session.path)?;
            let (own, _) = slices(&doc, &window, copies);
            // A recap restates turns that are already in the pack.
            let own: Vec<Slice> = own.into_iter().filter(|s| doc.turns[s.turn].kind != Kind::Recap || matches!(view, View::Read(_))).collect();
            Some(render(&doc, &session, &own, view, zone, cmd))
        })
        .collect();
    let unread = rendered.iter().filter(|b| b.is_none()).count();
    Ok((rendered.into_iter().flatten().filter(|b| !b.pieces.is_empty()).collect(), unread))
}

/// One file's worth of the pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub text: String,
    pub sessions: usize,
    pub prompts: usize,
    /// The first and last piece it holds.
    pub first: String,
    pub last: String,
}

impl Chunk {
    fn push(&mut self, sid: &str, last_sid: &mut String, piece: &Piece) {
        if self.text.is_empty() {
            self.first = piece.cursor.clone();
        }
        if last_sid != sid {
            self.sessions += 1;
            *last_sid = sid.to_string();
        }
        self.text.push_str(&piece.text);
        self.prompts += piece.prompts;
        self.last = piece.cursor.clone();
    }
}

/// Chunks of about `target` tokens, sessions in the order given. A session stays in one chunk
/// unless it alone passes the target; then it is cut between prompts.
pub fn plan(blocks: &[Block], target: usize) -> Vec<Chunk> {
    let limit = chars_for(target.max(1));
    let size = |b: &Block| b.pieces.iter().map(|p| p.text.chars().count()).sum::<usize>();
    // Filling every chunk to the target leaves the last reader a sliver, so aim for equal shares.
    let total: usize = blocks.iter().map(size).sum();
    let even = total.div_ceil(total.div_ceil(limit).max(1));
    let share = limit.min(even + even / 10);

    let empty = || Chunk { text: String::new(), sessions: 0, prompts: 0, first: String::new(), last: String::new() };
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut cur = empty();
    let mut used = 0usize;
    let mut last_sid = String::new();
    let mut close = |cur: &mut Chunk, used: &mut usize, last_sid: &mut String| {
        if !cur.text.is_empty() {
            chunks.push(std::mem::replace(cur, empty()));
        }
        *used = 0;
        last_sid.clear();
    };
    for b in blocks {
        let whole = size(b);
        if whole > limit {
            close(&mut cur, &mut used, &mut last_sid);
            for p in &b.pieces {
                let n = p.text.chars().count();
                if used > 0 && used + n > limit {
                    close(&mut cur, &mut used, &mut last_sid);
                }
                cur.push(&b.sid, &mut last_sid, p);
                used += n;
            }
            close(&mut cur, &mut used, &mut last_sid);
            continue;
        }
        if used > 0 && used + whole > share {
            close(&mut cur, &mut used, &mut last_sid);
        }
        for p in &b.pieces {
            cur.push(&b.sid, &mut last_sid, p);
        }
        used += whole;
    }
    close(&mut cur, &mut used, &mut last_sid);
    chunks
}

/// Write each chunk to `<dir>/chunk-NN.txt`, replacing the chunk files of an earlier pack.
pub fn write(chunks: &[Chunk], dir: &Path) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
    let ours = |name: &str| name.strip_prefix("chunk-").and_then(|n| n.strip_suffix(".txt")).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    for entry in std::fs::read_dir(dir)?.flatten() {
        if entry.file_name().to_str().is_some_and(ours) {
            std::fs::remove_file(entry.path())?;
        }
    }
    let digits = chunks.len().to_string().len().max(2);
    chunks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let path = dir.join(format!("chunk-{:0digits$}.txt", i + 1));
            std::fs::write(&path, &c.text).with_context(|| format!("could not write {}", path.display()))?;
            Ok(path)
        })
        .collect()
}

/// Sessions in the pack: one cut across chunks is counted in each, so it is taken off once per cut.
fn total_sessions(chunks: &[Chunk]) -> usize {
    let sid = |cursor: &str| cursor.split('/').next().unwrap_or_default().to_string();
    let continued = chunks.windows(2).filter(|w| sid(&w[0].last) == sid(&w[1].first)).count();
    chunks.iter().map(|c| c.sessions).sum::<usize>() - continued
}

/// The plan as text: totals, what was not read, and one line per chunk.
pub fn text(view: View, chunks: &[Chunk], files: &[PathBuf], left_out: &str) -> String {
    let chars: usize = chunks.iter().map(|c| c.text.chars().count()).sum();
    let mut out = format!(
        "view {} · {} · {} · {} · {}\n{left_out}",
        view.name(),
        plural(total_sessions(chunks), "session", "sessions"),
        plural(chunks.iter().map(|c| c.prompts).sum(), "prompt", "prompts"),
        fmt_tok(chars),
        plural(chunks.len(), "chunk", "chunks")
    );
    let of = chunks.len();
    for (i, (c, file)) in chunks.iter().zip(files).enumerate() {
        out.push_str(&format!(
            "{}/{of}  {}  {}  {}  {}\n",
            i + 1,
            file.display(),
            plural(c.sessions, "session", "sessions"),
            plural(c.prompts, "prompt", "prompts"),
            fmt_tok(c.text.chars().count())
        ));
    }
    if chunks.is_empty() {
        out.push_str("nothing in scope to pack\n");
    }
    out
}

/// `{view, scope, totals, chunks: [{i, of, file, tokens, sessions, prompts, first, last}]}`.
pub fn plan_json(view: View, scope: Value, not_read: Value, chunks: &[Chunk], files: &[PathBuf]) -> Value {
    let of = chunks.len();
    json!({
        "view": view.name(),
        "scope": scope,
        "totals": {
            "sessions": total_sessions(chunks),
            "prompts": chunks.iter().map(|c| c.prompts).sum::<usize>(),
            "tokens": chunks.iter().map(|c| tok(c.text.chars().count())).sum::<usize>(),
            "chunks": of,
            "not_read": not_read,
        },
        "chunks": chunks.iter().zip(files).enumerate().map(|(i, (c, file))| json!({
            "i": i + 1,
            "of": of,
            "file": file,
            "tokens": tok(c.text.chars().count()),
            "sessions": c.sessions,
            "prompts": c.prompts,
            "first": c.first,
            "last": c.last,
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn blocks_of(sizes: &[Vec<usize>]) -> Vec<Block> {
        sizes
            .iter()
            .enumerate()
            .map(|(s, pieces)| Block {
                sid: format!("s{s}"),
                pieces: pieces.iter().enumerate().map(|(p, n)| Piece { text: "x".repeat(*n), cursor: format!("s{s}/{p}"), prompts: 1 }).collect(),
            })
            .collect()
    }

    #[test]
    fn a_session_larger_than_the_target_is_cut_between_prompts() {
        let blocks = blocks_of(&[vec![40, 40], vec![300, 300, 300], vec![40]]);
        let chunks = plan(&blocks, 100);
        let spans: Vec<(&str, &str, usize)> = chunks.iter().map(|c| (c.first.as_str(), c.last.as_str(), c.sessions)).collect();
        assert_eq!(spans, vec![("s0/0", "s0/1", 1), ("s1/0", "s1/0", 1), ("s1/1", "s1/1", 1), ("s1/2", "s1/2", 1), ("s2/0", "s2/0", 1)]);
        assert_eq!(total_sessions(&chunks), 3);
    }

    #[test]
    fn a_plan_of_one_session_and_one_prompt_counts_each_in_the_singular() {
        let first = |sizes: &[Vec<usize>]| {
            let chunks = plan(&blocks_of(sizes), 1000);
            text(View::Prompts, &chunks, &[], "").lines().next().unwrap().to_string()
        };
        assert_eq!(first(&[vec![40]]), "view prompts · 1 session · 1 prompt · ~10 tok · 1 chunk");
        assert_eq!(first(&[vec![40], vec![40]]), "view prompts · 2 sessions · 2 prompts · ~20 tok · 1 chunk");
    }

    proptest! {
        #[test]
        fn chunks_hold_each_piece_once_and_in_order_and_split_only_a_session_over_the_target(
            sizes in proptest::collection::vec(proptest::collection::vec(1usize..600, 1..6), 0..9),
            target in 10usize..400,
        ) {
            let blocks = blocks_of(&sizes);
            let chunks = plan(&blocks, target);
            let packed: String = chunks.iter().map(|c| c.text.as_str()).collect();
            let whole: String = blocks.iter().flat_map(|b| b.pieces.iter().map(|p| p.text.as_str())).collect();
            prop_assert_eq!(packed, whole);
            prop_assert_eq!(chunks.iter().map(|c| c.prompts).sum::<usize>(), sizes.iter().map(Vec::len).sum::<usize>());
            prop_assert!(chunks.iter().all(|c| !c.text.is_empty()));
            for pair in chunks.windows(2) {
                let (a, b) = (pair[0].last.split('/').next().unwrap(), pair[1].first.split('/').next().unwrap());
                if a == b {
                    let s: usize = a[1..].parse().unwrap();
                    prop_assert!(sizes[s].iter().sum::<usize>() > target * 4, "session {} fits the target and was split", a);
                }
            }
            prop_assert_eq!(total_sessions(&chunks), sizes.len());
        }
    }
}
