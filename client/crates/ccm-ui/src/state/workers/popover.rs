//! The Workers popover (⌘J) over the open session's family: its folds and the keyboard's place in its tree.

use rune::{Key as Press, KeyEvent, Tx};

use ccm_domain::SessionId;

use crate::list::workers::{Entry, Folds, Key, Tree};
use crate::state::{State, Surface, keys};

#[derive(Default)]
pub struct Popover {
    folds: Folds,
    /// The line the arrows moved to; until then Return takes the open worker's, else the first.
    cursor: Option<Key>,
}

/// The popover surface, which takes focus as it opens so arrows, folds and Return work at once.
pub const WORKERS_POPOVER: &str = "workers-popover";

/// The line's element.
pub fn entry_key(key: &Key) -> String {
    match key {
        Key::Worker(id) => format!("worker:{id}"),
        Key::Finished(None) => "workers-finished".to_owned(),
        Key::Finished(Some(id)) => format!("workers-finished:{id}"),
    }
}

impl State {
    pub fn workers_open(&self) -> bool {
        self.overlays.is_open(&Surface::Workers)
    }

    /// The header's button and ⌘J: opens the popover in place of any menu, or closes it. False without workers to show, or
    /// under a dialog or the keys sheet, which own the keyboard.
    pub fn toggle_workers(&mut self, tx: &mut Tx) -> bool {
        if self.workers_open() {
            self.overlays.close_surface(&Surface::Workers);
            return true;
        }
        if self.chat.keys_open || self.overlays.layers().iter().any(|l| !l.surface.is_menu()) {
            return false;
        }
        self.open_workers("", tx)
    }

    /// Opens `row`'s session with its workers up, revealing any matching `query`.
    pub fn show_workers(&mut self, row: &SessionId, query: &str, tx: &mut Tx) {
        self.clear_selection();
        self.select(&self.opened_by(row));
        self.open_workers(query, tx);
    }

    fn open_workers(&mut self, query: &str, tx: &mut Tx) -> bool {
        let Some(owner) = self.workers_owner() else { return false };
        self.close_menu();
        self.close_usage();
        self.close_dock_menus();
        self.workers.popover = Popover::default();
        let words = query.trim().to_lowercase();
        if !words.is_empty() {
            let matches: Vec<SessionId> = self
                .workers
                .graph
                .descendants(&self.workers.owner(&owner))
                .into_iter()
                .filter(|id| self.worker_matches(id, &words))
                .collect();
            let mut folds = Folds::new();
            self.with_tree(|tree| {
                for id in &matches {
                    folds.extend(tree.revealing(id));
                }
            });
            self.workers.popover.folds = folds;
            if let Some(first) = matches.first() {
                let key = Key::Worker(first.clone());
                tx.scroll_into_view(entry_key(&key));
                self.workers.popover.cursor = Some(key);
            }
        } else if let Some(worker) = self.viewing_worker().cloned() {
            self.workers.popover.folds = self.with_tree(|tree| tree.revealing(&worker)).unwrap_or_default();
            tx.scroll_into_view(entry_key(&Key::Worker(worker)));
        }
        self.overlays.open(Surface::Workers);
        tx.focus(WORKERS_POPOVER, false);
        true
    }

    fn with_tree<R>(&self, read: impl FnOnce(&Tree<'_>) -> R) -> Option<R> {
        let owner = self.workers.owner(&self.workers_owner()?);
        Some(read(&Tree::new(&self.workers.graph, &owner, |id| self.workers.state(id))))
    }

    /// The popover's lines as its folds leave them.
    pub fn worker_entries(&self) -> Vec<Entry> {
        self.with_tree(|tree| tree.entries(&self.workers.popover.folds)).unwrap_or_default()
    }

    /// The line the keys are on, once the arrows moved or a match revealed it.
    pub fn worker_cursor(&self, entries: &[Entry]) -> Option<usize> {
        let steered = self.workers.popover.cursor.is_some();
        (steered && !entries.is_empty()).then(|| self.worker_line(entries))
    }

    fn worker_line(&self, entries: &[Entry]) -> usize {
        let at = |key: &Key| entries.iter().position(|e| e.key == *key);
        let open = || at(&Key::Worker(self.active.clone()?));
        self.workers.popover.cursor.as_ref().and_then(at).or_else(open).unwrap_or_default()
    }

    /// Opens or folds the line `key`.
    pub fn fold_workers(&mut self, key: &Key, open: bool) {
        self.workers.popover.folds.insert(key.clone(), open);
    }

    /// The listed main session this popover can return to while viewing an attached worker.
    pub fn workers_main(&self) -> Option<SessionId> {
        self.viewing_worker()?;
        let owner = self.workers_owner()?;
        self.data.row(&owner).map(|_| owner)
    }

    /// Returns from an attached worker to its main session and closes the popover.
    pub fn open_workers_main(&mut self) {
        if let Some(owner) = self.workers_main() {
            self.overlays.close_surface(&Surface::Workers);
            self.select(&owner);
        }
    }

    /// A press on a line: a worker opens, a fold turns.
    pub fn take_worker(&mut self, entry: &Entry) {
        match &entry.key {
            Key::Worker(id) => {
                self.overlays.close_surface(&Surface::Workers);
                self.select(id);
            }
            fold => self.fold_workers(fold, entry.open != Some(true)),
        }
    }
}

/// The popover's `on_key_preview`: ↑/↓ move, ←/→ fold and unfold, Return on the popover surface takes the line (and on
/// a button Tab reached belongs to that button), and every other key goes to the window's keymap.
pub fn on_workers_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let bare = !(ev.mods.cmd || ev.mods.alt || ev.mods.ctrl || ev.mods.shift);
    let entries = s.worker_entries();
    let at = s.worker_line(&entries);
    let Some(entry) = entries.get(at).filter(|_| bare) else {
        return keys::on_preview(s, ev, tx);
    };
    let viewed = matches!(&entry.key, Key::Worker(id) if s.active_id() == Some(id));
    let marked = viewed || s.worker_cursor(&entries).is_some();
    let to = match &ev.key {
        // With no line marked yet, the first arrow marks one; from there each moves.
        Press::Down if marked => (at + 1).min(entries.len() - 1),
        Press::Up if marked => at.saturating_sub(1),
        Press::Down | Press::Up => at,
        Press::Right if entry.open == Some(false) => {
            s.fold_workers(&entry.key, true);
            at
        }
        Press::Left if entry.open == Some(true) => {
            s.fold_workers(&entry.key, false);
            at
        }
        Press::Left => entries[..at].iter().rposition(|e| e.depth < entry.depth).unwrap_or(at),
        Press::Right => at,
        // On a button Tab reached, Return is that button's.
        Press::Enter if tx.focused() == Some(WORKERS_POPOVER) => {
            s.take_worker(entry);
            return true;
        }
        _ => return keys::on_preview(s, ev, tx),
    };
    let key = entries[to].key.clone();
    tx.scroll_into_view(entry_key(&key));
    s.workers.popover.cursor = Some(key);
    true
}
