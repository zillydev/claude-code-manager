//! The finished replies the user has not read, which ↓ counts and an unread session lands on. A reply is a run of turns
//! with no prompt between them, so one and the error or Stop that ended it count once; a run still being written does not.

use ccm_domain::backend::transcript::{Turn, TurnKind};

use super::live::{LivePiece, LiveRow};
use super::{RowKind, TranscriptView};
use crate::tokens::transcript::{JUMP_TOP, MEASURE_SLOP};

/// Whose move the session is, as the unread count reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// A turn is being written.
    Running,
    /// Its host waits on a card, whose reply may only be live yet.
    Asking,
    Ended,
}

/// What the window knows of the shown session's reading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    /// Read up to here (epoch ms).
    pub seen_ms: i64,
    /// The last call whose card was read.
    pub seen_call: Option<String>,
    /// The list reads it as holding a turn newer than that.
    pub unread: bool,
    pub turn: Move,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unread {
    pub count: usize,
    /// The first one's row among every row the list draws, and its key.
    pub(super) first: Option<(usize, String)>,
    /// The first one's top is still below where ↓ lands it.
    pub ahead: bool,
}

/// The live reply a host waits on a card under.
struct Asked {
    /// Its row: the settled one it continues, if any.
    at: usize,
    /// When its newest block came; a block first heard of in a host's snapshot has no time.
    ms: Option<i64>,
    /// The call that asked, which tells it from any other.
    call: String,
}

enum Says {
    Reply,
    /// Hands the CLI its next move, or was typed by the user: replies either side of it are two.
    Prompt,
    Aside,
}

fn says(turn: &Turn) -> Says {
    match turn.kind {
        TurnKind::Assistant { .. } | TurnKind::ApiError { .. } | TurnKind::Interrupted => Says::Reply,
        TurnKind::User { .. }
        | TurnKind::Command { .. }
        | TurnKind::Bash { .. }
        | TurnKind::TaskNotification { .. }
        | TurnKind::PeerMessage { .. } => Says::Prompt,
        TurnKind::System { .. } | TurnKind::Compaction { .. } => Says::Aside,
    }
}

/// When the last of `turn` was written: a reply merges several lines, and `at_ms` is only the first one's.
fn written_ms(turn: &Turn) -> Option<i64> {
    let blocks = match &turn.kind {
        TurnKind::Assistant { block_times, .. } => block_times.as_slice(),
        _ => &[],
    };
    blocks.iter().flatten().copied().chain(turn.at_ms).max()
}

impl TranscriptView {
    pub fn unread(&self) -> &Unread {
        &self.unread
    }

    /// The view shows the bottom of the session's newest transcript. Until its landing settles, `Scroll::at_bottom` may
    /// be the last session's: Rune says where a landing left the scroll a frame late.
    pub fn at_end(&self) -> bool {
        self.settled && self.land.is_none() && !self.branched && self.scroll.at_bottom()
    }

    /// The last landing's number, which keys the mark drawn anew with it (`settle`).
    pub fn landing(&self) -> u64 {
        self.landing
    }

    /// Landing `landing`'s mark laid out, which Rune reports just after where the scroll stands; true when that settles
    /// the view.
    pub(super) fn settle(&mut self, landing: u64) -> bool {
        let settles = !self.settled && self.landed && landing == self.landing;
        self.settled |= settles;
        settles
    }

    /// When the newest turn the view holds was written, a live reply's blocks included while its host waits on a card.
    pub(in crate::state) fn newest_ms(&self, turn: Move) -> Option<i64> {
        let live = (turn == Move::Asking).then(|| self.asked().and_then(|asked| asked.ms)).flatten();
        self.turns().iter().rev().find_map(written_ms).max(live)
    }

    /// Counts again what `read` leaves unread (nothing on a rewound branch); true when what ↓ draws changed.
    pub(in crate::state) fn place_unread(&mut self, read: Option<Read>) -> bool {
        let (count, first) = read.filter(|_| !self.branched).map_or((0, None), |read| self.unread_since(&read));
        let first = first.and_then(|at| Some((at, self.entry(at)?.key.clone())));
        let was = std::mem::replace(&mut self.unread, Unread { count, first, ahead: false });
        self.unread.ahead = self.unread_ahead();
        (was.count, was.ahead) != (self.unread.count, self.unread.ahead)
    }

    /// Where the first unread reply is, read again after the scroll or a row moved; true when ↓ now goes elsewhere.
    pub(super) fn unread_moved(&mut self) -> bool {
        let ahead = self.unread_ahead();
        std::mem::replace(&mut self.unread.ahead, ahead) != ahead
    }

    pub(super) fn is_first_unread(&self, key: &str) -> bool {
        self.unread.first.as_ref().is_some_and(|(_, first)| first == key)
    }

    fn unread_ahead(&self) -> bool {
        let Some((at, key)) = &self.unread.first else { return false };
        let (Some(view), Some(shown)) = (self.scroll.viewport(), self.scroll.shown()) else { return true };
        if !shown.contains(at) {
            return *at >= shown.end;
        }
        self.heights.y(key).is_none_or(|y| y > view[1] + JUMP_TOP + 2.0 * MEASURE_SLOP)
    }

    /// How many replies `read` leaves unread, and the first one's row, newest first until one was read.
    fn unread_since(&self, read: &Read) -> (usize, Option<usize>) {
        let (mut count, mut first, mut in_reply) = (0, None, false);
        if read.turn == Move::Asking
            && let Some(asked) = self.asked()
            && read.seen_call.as_ref() != Some(&asked.call)
            && asked.ms.is_none_or(|ms| ms > read.seen_ms)
        {
            (count, first, in_reply) = (1, Some(asked.at), true);
        }
        if !read.unread {
            return (count, first);
        }
        let turns = self.turns();
        let drawn = || self.rows.iter().enumerate().rev().filter(|(_, r)| matches!(r.kind, RowKind::Turn(_)));
        let mut rows = drawn().peekable();
        // While the running turn's own prompt is not in the file yet, its last reply is an ended turn's.
        let mut ended = read.turn != Move::Running || self.opening;
        // Every turn is read, as a prompt the mode hides still parts two replies; only a drawn one is there to count.
        for (n, turn) in turns.iter().enumerate().rev() {
            while rows.next_if(|(_, r)| r.turn > n).is_some() {}
            let row = rows.peek().filter(|(_, r)| r.turn == n).map(|(at, _)| *at);
            match says(turn) {
                Says::Prompt => (ended, in_reply) = (true, false),
                Says::Reply if ended => match written_ms(turn) {
                    Some(ms) if ms <= read.seen_ms => break,
                    None if !in_reply => {}
                    _ if row.is_none() => {}
                    _ => {
                        count += usize::from(!in_reply);
                        (first, in_reply) = (row, true);
                    }
                },
                Says::Reply | Says::Aside => {}
            }
        }
        // No drawn reply is newer (the mode hides it, or the file ends in a prompt), yet the sidebar's dot says unread:
        // the badge agrees with it.
        if count == 0 && read.turn == Move::Ended {
            let typed = |r: &super::Row| turns.get(r.turn).is_some_and(|t| matches!(t.kind, TurnKind::User { .. }));
            first = drawn().find(|(_, r)| !typed(r)).or_else(|| drawn().next()).map(|(at, _)| at);
            count = usize::from(first.is_some());
        }
        (count, first)
    }

    /// The call the live reply waits on a card for.
    pub(in crate::state) fn asked_call(&self) -> Option<String> {
        self.asked().map(|asked| asked.call)
    }

    fn asked(&self) -> Option<Asked> {
        let read = |at: usize, key: &str, blocks: &[LivePiece]| Asked {
            at,
            ms: blocks.iter().filter_map(|b| b.at_ms).max(),
            call: blocks.iter().rev().find_map(|b| b.tool_id.clone()).unwrap_or_else(|| key.to_owned()),
        };
        if let Some(e) = &self.tail.extends {
            return Some(read(self.rows.iter().rposition(|r| r.key == e.key)?, &e.key, &e.blocks));
        }
        self.tail.rows.iter().enumerate().rev().find_map(|(at, r)| match &r.kind {
            RowKind::Live(LiveRow::Reply { blocks, .. }) => Some(read(self.rows.len() + at, &r.key, blocks)),
            _ => None,
        })
    }
}
