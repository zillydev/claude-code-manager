//! Archived sessions in this window: which rows are put away, the fold at the list's end that holds them, and archiving
//! with its Undo. Archiving is instant; what is still at work is left out and said so.

use std::collections::{BTreeMap, BTreeSet};

use ccm_domain::archive::{archived, older, stamp};
use ccm_domain::backend::MetaCommand;
use ccm_domain::machines::focus::escape::KeyFocus;
use ccm_domain::{MachineId, SessionId, SessionRow};
use rune::Tx;

use super::moment::{self, Moment};
use super::{Failure, RowAction, State};
use crate::list::filter::last_turn_ms;
use crate::tokens::glyphs::Status;
use crate::tokens::transcript::delay;

/// The fold's row in the list.
pub const FOLD: &str = "archived-fold";

#[derive(Debug, Default)]
pub struct Archive {
    /// The fold shows its rows.
    pub(super) open: bool,
    /// How many of the listed rows come before the fold, and how many it holds, shown or not.
    pub(super) active: usize,
    pub(super) held: usize,
    note: Option<Moment<Note>>,
}

/// What the last archive came to, for a while.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Note {
    /// The sessions Undo brings back: an earlier archive's still, when this one came to nothing.
    pub undo: Vec<SessionId>,
    /// This archive took any session, which its refusal is worded beside.
    took: bool,
    working: Vec<SessionId>,
    /// Machines whose `ccm` cannot keep the mark.
    older: BTreeSet<String>,
}

impl Note {
    /// What was left out of the archive and why, if anything was.
    pub fn refusal(&self) -> Option<String> {
        let working = match (self.working.len(), self.took) {
            (0, _) => None,
            (1, false) => Some("Not archived: it is still working or waiting for you".to_owned()),
            (_, false) => Some("None archived: they are still working or waiting for you".to_owned()),
            (n, true) => Some(format!("{n} skipped: still working or waiting for you")),
        };
        let older = self.older.iter().map(|m| older(m));
        let lines: Vec<String> = working.into_iter().chain(older).collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

/// A line of the sessions list.
pub enum Entry<'a> {
    Session(&'a SessionRow),
    /// The fold over the archived rows.
    Fold,
}

impl State {
    /// Whether `row` is archived and nothing keeps it in view: its work, or an attached worker's.
    pub fn is_archived(&self, row: &SessionRow) -> bool {
        archived(self.data.meta.sessions.get(row.id.as_str()), row) && !self.works(row)
    }

    /// Whether `row`'s session or a worker attached to it works or waits for the user, an offline machine's as last known.
    fn works(&self, row: &SessionRow) -> bool {
        let workers = self.workers.tally(&row.id).is_some_and(|t| t.running + t.background + t.waiting > 0);
        workers || !matches!(self.own_status(row), Status::Idle | Status::Unread)
    }

    /// How many archived rows the filters admit, which the fold counts.
    pub fn archived_len(&self) -> usize {
        self.archive.held
    }

    pub fn archive_open(&self) -> bool {
        self.archive.open
    }

    pub fn fold_archived(&mut self) {
        self.archive.open = !self.archive.open;
        self.relist();
    }

    /// How many lines the list draws, the fold's among them.
    pub fn entries_len(&self) -> usize {
        self.visible.len() + usize::from(self.archive.held > 0)
    }

    pub fn entry(&self, at: usize) -> Option<Entry<'_>> {
        let fold = self.archive.active;
        if self.archive.held == 0 || at < fold {
            return self.visible_row(at).map(Entry::Session);
        }
        if at == fold { Some(Entry::Fold) } else { self.visible_row(at - 1).map(Entry::Session) }
    }

    /// What a menu or the footer offers for `sessions`: archiving those still in the list, else bringing them back. An
    /// attached worker hides with its owner and an automation's session has its own tab, so neither is archived here.
    pub fn archive_action(&self, sessions: &[SessionId]) -> Option<RowAction> {
        let own = |row: &&SessionRow| !self.workers.graph().is_attached(&row.id);
        let rows = sessions.iter().filter_map(|id| self.data.row(id)).filter(own);
        let (away, here): (Vec<&SessionRow>, Vec<&SessionRow>) = rows.partition(|row| self.is_archived(row));
        let here: Vec<SessionId> = here.into_iter().filter(|row| !self.workers.is_apart(&row.id)).map(|row| row.id.clone()).collect();
        if !here.is_empty() {
            return Some(RowAction::Archive(here));
        }
        (!away.is_empty()).then(|| RowAction::Unarchive(away.into_iter().map(|row| row.id.clone()).collect()))
    }

    /// The footer's Archive or Unarchive, of the pick.
    pub fn archive_pick(&mut self, tx: &mut Tx) {
        let sessions: Vec<SessionId> = self.selection.iter().cloned().collect();
        if let Some(action) = self.archive_action(&sessions)
            && let Some(first) = sessions.into_iter().next()
        {
            self.take_row_action(first, action, tx);
        }
    }

    /// Archives those of `sessions` at rest, each on its own machine, and says which were not.
    pub(super) fn archive_sessions(&mut self, sessions: &[SessionId]) {
        // What another window or a host did since this one last drew.
        self.refresh();
        let mut note = Note::default();
        // Each session takes its own mark, so one dated ahead holds no other's next turn back.
        let mut batches: BTreeMap<(MachineId, u64), Vec<SessionRow>> = BTreeMap::new();
        let now = self.shared.now_ms();
        for row in sessions.iter().filter_map(|id| self.data.row(id)) {
            if self.works(row) {
                note.working.push(row.id.clone());
            } else if self.data.archives(&row.machine) == Some(false) {
                note.older.insert(self.data.label_of(&row.machine));
            } else {
                let at = stamp(now, self.workers_under(&row.id).into_iter().chain([row]));
                batches.entry((row.machine.clone(), at)).or_default().push(row.clone());
            }
        }
        self.selection.retain(|id| !sessions.contains(id));
        for ((_, at), rows) in batches {
            let ids: Vec<SessionId> = rows.iter().map(|r| r.id.clone()).collect();
            for row in &rows {
                self.mark_read(&row.id, last_turn_ms(row));
            }
            self.release_held(&ids);
            self.edit_meta(MetaCommand::SetArchived { sessions: ids.clone(), at_ms: Some(at) });
            note.undo.extend(ids);
        }
        note.took = !note.undo.is_empty();
        if !note.took
            && let Some(last) = self.archive.note.take()
        {
            note.undo = last.what.undo;
        }
        self.archive.note = Some(Moment::new(note));
        self.regroup();
    }

    /// Brings `sessions` back to the list, where the open one's row is shown.
    pub fn unarchive_sessions(&mut self, sessions: &[SessionId]) {
        let mut batches: BTreeMap<MachineId, Vec<SessionId>> = BTreeMap::new();
        for id in sessions {
            batches.entry(self.data.machine_of(id)).or_default().push(id.clone());
        }
        self.selection.retain(|id| !sessions.contains(id));
        if self.active.as_ref().is_some_and(|open| sessions.contains(open)) {
            self.owe_reveal(self.active.clone());
        }
        for sessions in batches.into_values() {
            self.edit_meta(MetaCommand::SetArchived { sessions, at_ms: None });
        }
    }

    /// A prompt is going to `session`: talking to it brings it back.
    pub(super) fn unarchive_sent(&mut self, session: &SessionId) {
        if self.data.meta.sessions.get(session.as_str()).is_some_and(|m| m.archived_at_ms.is_some()) {
            self.unarchive_sessions(std::slice::from_ref(session));
        }
    }

    pub fn archive_note(&self) -> Option<&Note> {
        self.archive.note.as_ref().map(|m| &m.what)
    }

    /// What the last archive did, while it did anything.
    pub fn archive_says(&self, note: &Note) -> Option<String> {
        match note.undo.as_slice() {
            [] => None,
            [one] => Some(format!("Archived {}", self.data.name_of(one))),
            many => Some(format!("Archived {} sessions", many.len())),
        }
    }

    pub fn dismiss_archive_note(&mut self) {
        self.archive.note = None;
    }

    /// The strip's Undo.
    pub fn undo_archive(&mut self) {
        if let Some(note) = self.archive.note.take() {
            self.unarchive_sessions(&note.what.undo);
        }
    }

    /// ⌘Z: the archive's while its strip offers it, unless a field holding text may have an edit of its own to undo.
    pub(super) fn undo_archive_key(&mut self) -> bool {
        let editing = match self.focus {
            KeyFocus::Composer => !self.chat.draft.text.is_empty(),
            KeyFocus::FindField | KeyFocus::EscLocal | KeyFocus::Other => true,
            KeyFocus::Transcript | KeyFocus::Dock | KeyFocus::Body => false,
        };
        let offered = self.archive_note().is_some_and(|note| !note.undo.is_empty());
        if offered && !editing {
            self.undo_archive();
        }
        offered && !editing
    }

    /// The meta changed: Undo no longer offers what came back by itself, in another window or by the daemon's refusal.
    pub(super) fn follow_archive_note(&mut self) {
        let marked = |id: &SessionId| self.data.meta.sessions.get(id.as_str()).is_some_and(|m| m.archived_at_ms.is_some());
        let Some(Moment { what: note, .. }) = &mut self.archive.note else { return };
        note.undo.retain(marked);
        if note.undo.is_empty() && note.refusal().is_none() {
            self.archive.note = None;
        }
    }

    pub(super) fn flush_archive_note(&mut self, now: f64, tx: &mut Tx) -> bool {
        moment::flush(&mut self.archive.note, delay::ARCHIVED, now, tx)
    }

    /// Why a machine refused an archive this app had taken as done, until dismissed in any window.
    pub fn archive_error(&self) -> Option<&Failure> {
        self.data.archive_failure.as_ref()
    }

    pub fn dismiss_archive_error(&mut self) {
        self.shared.dismiss_archive_failure();
    }
}
