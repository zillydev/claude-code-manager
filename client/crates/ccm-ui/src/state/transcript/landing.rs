//! Where an opened transcript lands and where a jump lands: the first unread reply of a session just opened (its bottom
//! when all is read), a jumped-to message or lane mark's row (or the banner saying why the drawn rows miss it), and the row a mode switch keeps in place.

use ccm_domain::jump::{self, Located};

use super::{Land, Miss, RowKind, TranscriptView};
use crate::tokens::transcript::JUMP_TOP;

impl TranscriptView {
    /// Asks to land on `message` once the rows draw (now, when they already do).
    pub(super) fn jump_to(&mut self, message: String) {
        self.land = Some(Land::Message(message));
        self.miss = None;
    }

    /// Asks to land on lane mark `target`'s row, where its tick sits; a mode-hidden mark's message instead, whose miss
    /// the banner explains.
    pub(super) fn jump_to_mark(&mut self, target: String) {
        let mark = self.lane().iter().find(|m| m.target == target && !m.hidden);
        match mark.and_then(|m| self.rows.get(m.row)).map(|r| r.key.clone()) {
            Some(key) => {
                self.land = Some(Land::Mark { key, message: target });
                self.miss = None;
            }
            None => self.jump_to(target),
        }
    }

    /// A missed jump looks again once what draws changed: a message drawn now is jumped to (true), and one still
    /// missed keeps its banner saying why.
    pub(super) fn relocate_miss(&mut self) -> bool {
        let (Some(t), Some(miss)) = (&self.transcript, &mut self.miss) else { return false };
        match jump::locate(&miss.message, &t.turns, &self.kept) {
            Located::Drawn(_) => {
                let message = std::mem::take(&mut miss.message);
                self.jump_to(message);
                true
            }
            located => {
                miss.located = located;
                false
            }
        }
    }

    /// The landing owed, resolved against the drawn rows; a miss scrolls only a view that has not landed yet.
    pub(super) fn take_landing(&mut self) -> Option<Landing> {
        let t = self.transcript.as_ref()?;
        let land = self.land.take()?;
        let first = !std::mem::replace(&mut self.landed, true);
        self.landing += 1;
        // Held at the bottom it already shows, the scroll has nothing new to say.
        self.settled &= land == Land::Bottom && self.scroll.at_bottom();
        let message = match land {
            Land::Bottom => return Some(Landing::Bottom),
            Land::Newest => return Some(self.newest()),
            Land::Keep { key, turn, at } => {
                if self.rows.iter().any(|r| r.key == key) {
                    return Some(Landing::Keep(key, at));
                }
                // The kept row is hidden now: the next one drawn tops the view, since `at` measured the hidden row.
                let next = self.rows.iter().find(|r| r.turn >= turn);
                return Some(next.map_or(Landing::Bottom, |r| Landing::Keep(r.key.clone(), 0.0)));
            }
            Land::Message(message) => message,
            Land::Mark { key, message } => match self.rows.iter().position(|r| r.key == key) {
                Some(at) => return Some(Landing::Row(at)),
                None => message,
            },
        };
        match jump::locate(&message, &t.turns, &self.kept) {
            Located::Drawn(at) => {
                let turn = self.kept.get(at).copied().unwrap_or_default();
                let row = self.rows.iter().rposition(|r| r.turn <= turn && matches!(r.kind, RowKind::Turn(_)));
                Some(row.map_or(Landing::Bottom, Landing::Row))
            }
            located => {
                self.miss = Some(Miss { message, located });
                Some(if first { self.newest() } else { Landing::Stay })
            }
        }
    }

    /// The first unread reply's top, which Rune holds at the bottom when what follows fits the view.
    fn newest(&self) -> Landing {
        self.unread.first.as_ref().map_or(Landing::Bottom, |(_, key)| Landing::Keep(key.clone(), JUMP_TOP))
    }
}

/// Where a landing scrolls.
pub(super) enum Landing {
    Bottom,
    /// Nowhere: a missed jump's banner shows over the view the reader is in.
    Stay,
    Row(usize),
    /// Row `key`'s top, so far below the viewport's.
    Keep(String, f32),
}
