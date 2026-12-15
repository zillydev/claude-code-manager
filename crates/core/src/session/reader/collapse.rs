//! An Antigravity coordinator's board wakeups, folded into one line per run: each `[swarm] new board message #N`
//! notice, the `[board] the latest message is #N` notice after it, and the silent turn that reads the board and waits
//! again say nothing the board itself does not. A turn that starts, kills or renames a worker ends the run. Display only: ordinals stay, and `show` and `--detail full` print
//! the turns.

use std::sync::OnceLock;

use regex::Regex;

use super::paging::Piece;
use super::view::{Detail, Opts};
use serde_json::Value;

use super::{Call, Doc, Kind, Op, Turn};

/// What a turn is to a wakeup run.
#[derive(Debug, PartialEq, Eq)]
enum Role {
    /// `[swarm] new board message #N`: opens a run, and counts as a wakeup for seq N.
    Wake(u64),
    /// A `[board]` notice, or an assistant turn with no text whose calls all read, post or wait on the board or read
    /// the swarm's state, and spawn nothing.
    Quiet,
    Other,
}

/// `swarm` actions that only read the swarm; any other (`add`, `kill`, `title`) changes it, so its turn prints.
const READS: [&str; 5] = ["status", "list", "members", "read", "board"];

fn quiet(doc: &Doc, t: &Turn, c: &Call) -> bool {
    let action = c.input.get("action").or_else(|| c.input.get("Action")).and_then(Value::as_str).unwrap_or_default();
    let reads = match c.op() {
        Some(Op::Message) => true,
        Some(Op::Swarm) => c.name == "swarm_wait" || READS.contains(&action.to_ascii_lowercase().as_str()),
        _ => false,
    };
    reads && doc.origin.marks.spawn(t.n, c.k).is_empty()
}

fn role(doc: &Doc, t: &Turn) -> Role {
    static WAKE: OnceLock<Option<Regex>> = OnceLock::new();
    static LATEST: OnceLock<Option<Regex>> = OnceLock::new();
    let wake = WAKE.get_or_init(|| Regex::new(r"^\[swarm\] new board message #(\d+)$").ok()).as_ref();
    let latest = LATEST.get_or_init(|| Regex::new(r"^\[board\] the latest message is #\d+").ok()).as_ref();
    match t.kind {
        Kind::System => {
            let text = t.prose();
            let text = text.trim();
            match wake.and_then(|re| re.captures(text)).and_then(|c| c[1].parse().ok()) {
                Some(n) => Role::Wake(n),
                None if latest.is_some_and(|re| re.is_match(text)) => Role::Quiet,
                None => Role::Other,
            }
        }
        Kind::Assistant if t.prose().trim().is_empty() && t.calls().all(|c| quiet(doc, t, c)) => {
            Role::Quiet
        }
        _ => Role::Other,
    }
}

/// `pieces` with each maximal run of wakeup pieces in one segment folded into one piece naming the board posts
/// that woke it. `read` sets the line's style: a turn header's, else an outline entry's.
pub(super) fn fold(doc: &Doc, pieces: Vec<Piece>, o: &Opts, read: bool) -> Vec<Piece> {
    let Some(board) = doc.origin.marks.board.as_deref().filter(|_| o.detail != Detail::Full) else { return pieces };
    let mut out: Vec<Piece> = Vec::with_capacity(pieces.len());
    let mut run: Vec<Piece> = Vec::new();
    for p in pieces {
        let turns = &doc.turns[p.n - 1..p.last];
        let fits = |segment: usize| turns.iter().all(|t| t.segment == segment && role(doc, t) != Role::Other);
        let joins = run.first().is_some_and(|r| fits(doc.turns[r.n - 1].segment));
        if !joins {
            out.extend(line(doc, std::mem::take(&mut run), board, o, read));
        }
        if joins || (matches!(role(doc, &turns[0]), Role::Wake(_)) && fits(turns[0].segment)) {
            run.push(p);
        } else {
            out.push(p);
        }
    }
    out.extend(line(doc, run, board, o, read));
    out
}

/// `#15–#40 board · 9 wakeups (seq #10–#18) · <cmd> read <board> --from 10 --to 18`, for the pieces of one run.
fn line(doc: &Doc, run: Vec<Piece>, board: &str, o: &Opts, read: bool) -> Option<Piece> {
    let (first, last) = (run.first()?, run.last()?);
    let seqs: Vec<u64> = doc.turns[first.n - 1..last.last]
        .iter()
        .filter_map(|t| match role(doc, t) {
            Role::Wake(n) => Some(n),
            _ => None,
        })
        .collect();
    let (lo, hi) = (*seqs.iter().min()?, *seqs.iter().max()?);
    let span = if first.n == last.last { format!("#{}", first.n) } else { format!("#{}–#{}", first.n, last.last) };
    let seq = if lo == hi { format!("#{lo}") } else { format!("#{lo}–#{hi}") };
    let wakes = format!("{} wakeup{}", seqs.len(), if seqs.len() == 1 { "" } else { "s" });
    let entry = format!("{span} board · {wakes} (seq {seq}) · {} read {board} --from {lo} --to {hi}\n", o.cmd);
    let text = if read {
        format!("── {entry}\n")
    } else {
        // An outline entry that opens a segment carries the segment's header.
        let header: String = first.text.lines().take_while(|l| l.starts_with("── segment ")).map(|l| format!("{l}\n")).collect();
        header + &entry
    };
    Some(Piece { text, start: first.start.clone(), n: first.n, last: last.last, whole: first.whole.clone() })
}

#[cfg(test)]
mod tests;
