//! What a key or a button does to a todo, and what the store said to it. Done never asks: the row leaves at once, comes
//! back if the store refuses, and ⌘Z returns it with the claim it had.

use ccm_domain::backend::todos::{TodoCommand, TodoDoneBy, TodoItem, TodoOutcome, TodoScope, UndoReceipt};
use rune::Tx;

use super::TodosState;
use super::drafts::Field;
use crate::list::todos::scope_name;

/// What the last act did, and whether ⌘Z takes it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Band {
    pub says: String,
    pub failed: bool,
    pub undo: bool,
}

/// What an ask out to the store was for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Asked {
    Text {
        id: String,
        field: Field,
    },
    /// `did` is what the line says once it is done, `hid` whether the row left ahead of the answer, `reopens` whether the
    /// todo takes its held text again after it, `branch` whether it takes what is nested under the todo along.
    Act {
        id: String,
        did: String,
        undo: bool,
        hid: bool,
        reopens: bool,
        branch: bool,
    },
    Tags {
        id: String,
    },
    Undo(UndoReceipt),
    /// A new todo; another follows when `more`.
    Add {
        more: bool,
    },
    /// The bytes of an attachment, by its stored name.
    Read {
        name: String,
    },
}

impl Asked {
    /// The todo it changes.
    pub(super) fn about(&self) -> Option<&str> {
        match self {
            Asked::Text { id, .. } | Asked::Act { id, .. } | Asked::Tags { id } => Some(id),
            Asked::Undo(_) | Asked::Add { .. } | Asked::Read { .. } => None,
        }
    }
}

/// An act on the revision a todo is at once its other changes are stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Queued {
    /// Whether it was to end up done, whatever the change it waits for makes of it.
    Finish {
        done: bool,
    },
    Move(TodoScope),
}

/// The tags a todo is to have, sent one set at a time: a second tick while the first is out waits for its answer.
#[derive(Clone, Debug)]
pub(super) struct Tagging {
    base: Vec<String>,
    want: Vec<String>,
    sent: Option<Vec<String>>,
}

/// As the store writes one: lowercase, with no `#`. None when it takes no such tag.
pub(super) fn tag_of(typed: &str) -> Option<String> {
    let tag = typed.trim().trim_start_matches('#').to_lowercase();
    let ok = !tag.is_empty() && !tag.chars().any(|c| c == ',' || c.is_whitespace() || c.is_control());
    ok.then_some(tag)
}

fn same(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|t| b.contains(t))
}

fn quoted(title: &str) -> String {
    const SHOWN: usize = 48;
    let mut chars = title.chars();
    let head: String = chars.by_ref().take(SHOWN).collect();
    if chars.next().is_some() { format!("{}…", head.trim_end()) } else { head }
}

impl TodosState {
    pub(super) fn say(&mut self, says: impl Into<String>, undo: bool) {
        self.band = Some(Band { says: says.into(), failed: false, undo });
    }

    /// Labels `receipt` with what it takes back.
    fn offer(&mut self, receipt: UndoReceipt, says: impl Into<String>) {
        self.offers.push((receipt, Band { says: says.into(), failed: false, undo: true }));
    }

    /// What stands under the list: why the last act failed, else the act the next ⌘Z takes back.
    pub fn pill(&self) -> Option<&Band> {
        let failed = self.band.as_ref().filter(|b| b.failed);
        failed.or_else(|| {
            let next = self.shared.todo_undo(&self.key)?;
            self.offers.iter().find(|(receipt, _)| *receipt == next).map(|(_, band)| band)
        })
    }

    pub(super) fn say_failed(&mut self, says: impl Into<String>) {
        self.band = Some(Band { says: says.into(), failed: true, undo: false });
    }

    fn act(&mut self, item: &TodoItem, command: TodoCommand, did: String, undo: bool) {
        self.ask(command, Asked::Act { id: item.id.clone(), did, undo, hid: false, reopens: false, branch: false });
    }

    /// Holds `act` back while a change to `id` is out, as its answer moves the revision `act` must name.
    fn queue(&mut self, id: &str, act: Queued) -> bool {
        let busy = self.asks.values().any(|a| a.about() == Some(id));
        if busy && !self.queued.iter().any(|(of, a)| of == id && *a == act) {
            self.queued.push((id.to_owned(), act));
        }
        busy
    }

    pub(super) fn run_queued(&mut self, id: &str) {
        if self.asks.values().any(|a| a.about() == Some(id)) {
            return;
        }
        let (now, later) = std::mem::take(&mut self.queued).into_iter().partition(|(of, _)| of == id);
        self.queued = later;
        let now: Vec<(String, Queued)> = now;
        for (id, act) in now {
            match act {
                Queued::Finish { done } => {
                    if self.item(&id).is_some_and(|i| i.done_at_ms.is_some() != done) {
                        self.finish(&id);
                    }
                }
                Queued::Move(scope) => self.move_to_scope(&id, scope),
            }
        }
    }

    /// `field` was not saved, so nothing that waited for it goes out: sent again on its answer, it would never stop.
    fn drop_queued(&mut self, id: &str, field: Field) {
        let waiting = self.queued.len();
        self.queued.retain(|(of, _)| of != id);
        if self.queued.len() < waiting {
            self.say_failed(format!("Not done: the {} was not saved", field.name()));
        }
    }

    /// The ring, X and the header's button: done, or on a finished todo Reopen.
    pub fn finish(&mut self, id: &str) {
        let Some(item) = self.item(id).cloned() else { return };
        if self.list.is_gone(id) {
            return;
        }
        // What is still being typed is stored before a Done, on the same ordered lane. A finished todo takes no text, so
        // Reopen goes first and the text follows it.
        let reopens = item.done_at_ms.is_some();
        if !reopens {
            self.save(id, Field::Title);
            self.save(id, Field::Body);
        }
        if !reopens && self.drafts.unsaved().any(|(of, field, d)| of == id && !field.waits() && !d.saving()) {
            self.select(id);
            return self.say_failed("Settle your unsaved text first");
        }
        // A title or text still out on a finished todo is refused without moving its revision, so Reopen need not wait.
        let text_only = |a: &Asked| matches!(a, Asked::Text { field: Field::Title | Field::Body, .. });
        let clear = reopens && self.asks.values().filter(|a| a.about() == Some(id)).all(text_only);
        if !clear && self.queue(id, Queued::Finish { done: !reopens }) {
            return;
        }
        let revision = item.revision.clone();
        let (command, did) = if reopens {
            (TodoCommand::Reopen { id: id.to_owned(), revision }, format!("Reopened: {}", quoted(&item.title)))
        } else {
            (TodoCommand::Done { id: id.to_owned(), revision }, format!("Done: {}", quoted(&item.title)))
        };
        // A finished parent of open todos stays on the Open tab, ticked.
        let hid = reopens == self.done && (self.done || self.tree.open_below(id) == 0);
        if hid {
            self.hide(id);
        }
        self.ask(command, Asked::Act { id: id.to_owned(), did, undo: true, hid, reopens, branch: false });
    }

    /// C: releases a claimed todo, or lists the workspaces that may take it.
    pub fn claim_key(&mut self) {
        let Some(item) = self.selected() else { return };
        if item.done_at_ms.is_some() {
            return self.say_failed("Reopen it before claiming it");
        }
        if item.claimed_by.is_some() {
            self.release();
        } else if item.workspace.is_some() {
            self.say_failed("A workspace's own todo is claimed from its session");
        } else {
            self.open_menu(super::MenuKind::Claim);
        }
    }

    pub fn release(&mut self) {
        let Some(item) = self.selected().cloned() else { return };
        let Some(base) = item.claimed_by.clone() else { return };
        let from = item.claimed_by_name.clone().unwrap_or_else(|| "its workspace".to_owned());
        self.act(&item, TodoCommand::Release { id: item.id.clone(), base }, format!("Released from {from}"), true);
    }

    /// Claims the selected todo for `workspace`, no session named.
    pub(super) fn claim_for(&mut self, workspace: &str) {
        let Some(item) = self.selected().cloned() else { return };
        let name = scope_name(&TodoScope::Workspace(workspace.to_owned()), self.projects());
        let actor = TodoDoneBy { workspace: Some(workspace.to_owned()), session: None };
        let command = TodoCommand::Claim { id: item.id.clone(), base: item.claimed_by.clone(), force: false };
        self.ask_as(
            actor,
            command,
            Asked::Act { id: item.id, did: format!("Claimed for {name}"), undo: false, hid: false, reopens: false, branch: false },
        );
    }

    pub(super) fn move_to_scope(&mut self, id: &str, scope: TodoScope) {
        let Some(item) = self.item(id).cloned() else { return };
        if self.queue(id, Queued::Move(scope.clone())) {
            return;
        }
        let to = scope_name(&scope, self.projects());
        let command = TodoCommand::Move { id: item.id.clone(), revision: item.revision.clone(), scope };
        let did = format!("Moved to {to}");
        self.ask(command, Asked::Act { id: item.id, did, undo: true, hid: false, reopens: false, branch: true });
    }

    pub(super) fn block_on(&mut self, blocker: &str) {
        let Some(item) = self.selected().cloned() else { return };
        let command = TodoCommand::Block { id: item.id.clone(), after: vec![blocker.to_owned()] };
        self.act(&item, command, format!("Waits for {blocker}"), false);
    }

    pub fn unblock(&mut self, blocker: &str) {
        let Some(item) = self.selected().cloned() else { return };
        let command = TodoCommand::Unblock { id: item.id.clone(), blocker: blocker.to_owned() };
        self.act(&item, command, format!("No longer waits for {blocker}"), false);
    }

    /// Copies what names the claim: its session's id, else its workspace's name.
    pub fn copy_claim(&mut self, tx: &mut Tx) {
        let Some(item) = self.selected() else { return };
        let Some(claim) = &item.claimed_by else { return };
        let copied = claim.session.clone().or_else(|| item.claimed_by_name.clone()).unwrap_or_else(|| claim.workspace.clone());
        tx.copy(copied);
        self.say("Copied", false);
    }

    pub fn copy_id(&mut self, tx: &mut Tx) {
        if let Some(id) = self.selected_id().map(str::to_owned) {
            tx.copy(id.clone());
            self.say(format!("Copied {id}"), false);
        }
    }

    pub(super) fn copy_markdown(&mut self, tx: &mut Tx) {
        let Some(item) = self.selected() else { return };
        let mut out = format!("# {}\n", item.title);
        if !item.tags.is_empty() {
            out += &format!("\n{}\n", item.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" "));
        }
        if let Some(body) = &item.body {
            out += &format!("\n{body}\n");
        }
        for note in &item.notes {
            out += &format!("\n> {}\n", note.text.replace('\n', "\n> "));
        }
        tx.copy(out);
        self.say("Copied as Markdown", false);
    }

    // --- Tags.

    /// The tags the selected todo has, as they will be once every tick is stored.
    pub fn tags_of(&self, item: &TodoItem) -> Vec<String> {
        self.tagging.get(&item.id).map_or_else(|| item.tags.clone(), |t| t.want.clone())
    }

    pub(super) fn toggle_tag_on(&mut self, id: &str, tag: &str) {
        let Some(item) = self.item(id) else { return };
        let tags = item.tags.clone();
        let held = self.tagging.entry(id.to_owned()).or_insert_with(|| Tagging { base: tags.clone(), want: tags, sent: None });
        match held.want.iter().position(|t| t == tag) {
            Some(at) => drop(held.want.remove(at)),
            None => held.want.push(tag.to_owned()),
        }
        self.send_tags(id);
    }

    fn send_tags(&mut self, id: &str) {
        let Some(held) = self.tagging.get_mut(id).filter(|t| t.sent.is_none()) else { return };
        if same(&held.want, &held.base) {
            self.tagging.remove(id);
            return;
        }
        held.sent = Some(held.want.clone());
        let command = TodoCommand::SetTags { id: id.to_owned(), base: held.base.clone(), tags: held.want.clone() };
        self.ask(command, Asked::Tags { id: id.to_owned() });
    }

    fn tags_answered(&mut self, id: &str, outcome: TodoOutcome) {
        // Every stored set can be undone, the ones another tick follows too.
        if let TodoOutcome::Saved { receipt: Some(receipt), .. } = &outcome {
            self.offer(receipt.clone(), "Tags changed");
        }
        let stored = self.item(id).map(|i| i.tags.clone()).unwrap_or_default();
        let Some(held) = self.tagging.get_mut(id) else { return };
        let Some(sent) = held.sent.take() else { return };
        match outcome {
            TodoOutcome::Saved { .. } => {
                held.base = sent;
                let settled = same(&held.want, &held.base);
                if !settled {
                    return self.send_tags(id);
                }
                if same(&stored, &held.base) {
                    self.tagging.remove(id);
                }
                self.say("Tags changed", true);
            }
            // Someone else tagged it meanwhile: what was ticked here goes onto what it has now.
            TodoOutcome::Conflict { current } => {
                let (had, want) = (held.base.clone(), held.want.clone());
                held.base.clone_from(&current.tags);
                held.want = current.tags.iter().filter(|t| want.contains(t) || !had.contains(t)).cloned().collect();
                held.want.extend(want.into_iter().filter(|t| !had.contains(t) && !current.tags.contains(t)));
                self.send_tags(id);
            }
            TodoOutcome::Failed { error } => {
                self.tagging.remove(id);
                self.say_failed(error);
            }
            TodoOutcome::Attachment { .. } | TodoOutcome::UndoStale { .. } => {}
        }
    }

    /// A snapshot that shows the stored set takes the place of the one asked for.
    pub(super) fn follow_tagging(&mut self) {
        let doc = self.catalog.doc.clone();
        self.tagging.retain(|id, t| {
            t.sent.is_some() || !same(&t.want, &t.base) || !doc.items.iter().any(|i| i.id == *id && same(&i.tags, &t.base))
        });
    }

    // --- Undo.

    pub fn can_undo(&self) -> bool {
        self.shared.todo_undo(&self.key).is_some()
    }

    /// ⌘Z: one step per press, the latest first; a press while one is out follows it.
    pub fn undo(&mut self) {
        if self.asks.values().any(|a| matches!(a, Asked::Undo(_))) {
            self.undos += 1;
        } else if let Some(receipt) = self.shared.todo_undo(&self.key) {
            self.ask(TodoCommand::Undo(receipt.clone()), Asked::Undo(receipt));
        } else {
            self.undos = 0;
            self.say("Nothing to undo", false);
        }
    }

    fn undone(&mut self, sent: &UndoReceipt, outcome: TodoOutcome) {
        // The window's receipts lose this one on the same two answers.
        if matches!(outcome, TodoOutcome::Saved { .. } | TodoOutcome::UndoStale { .. }) {
            self.offers.retain(|(receipt, _)| receipt != sent);
        }
        match outcome {
            TodoOutcome::Saved { id, skipped_claim, .. } => {
                self.unhide(&id);
                self.own_branch(&id);
                let title = self.item(&id).map(|i| quoted(&i.title)).unwrap_or_else(|| id.clone());
                if skipped_claim {
                    let undo = self.can_undo();
                    let says = format!("Undone: {title}. Its old claim could not be restored");
                    self.band = Some(Band { says, failed: true, undo });
                } else {
                    self.say(format!("Undone: {title}"), false);
                }
                if self.list.listed().shown.contains(&id) {
                    self.select_listed(&id);
                }
            }
            TodoOutcome::UndoStale { id } => {
                let title = self.item(&id).map(|i| quoted(&i.title)).unwrap_or(id);
                let undo = self.can_undo();
                self.band = Some(Band { says: format!("Can’t undo: {title} changed since"), failed: true, undo });
            }
            TodoOutcome::Failed { error } => self.say_failed(error),
            TodoOutcome::Conflict { .. } | TodoOutcome::Attachment { .. } => {}
        }
        if self.undos > 0 {
            self.undos -= 1;
            self.undo();
        }
    }

    // --- Answers.

    pub(super) fn take_answer(&mut self, ask: u64, what: Asked, outcome: TodoOutcome) {
        match what {
            Asked::Undo(sent) => self.undone(&sent, outcome),
            Asked::Tags { id } => {
                if matches!(outcome, TodoOutcome::Saved { .. }) {
                    self.own_change(&id);
                }
                self.tags_answered(&id, outcome);
            }
            Asked::Text { id, field } => match outcome {
                TodoOutcome::Saved { id: saved, .. } => {
                    self.own_change(&saved);
                    self.text_saved(&id, field);
                }
                TodoOutcome::Conflict { current } => {
                    self.text_refused(&current, field);
                    self.drop_queued(&id, field);
                }
                TodoOutcome::Failed { error } => {
                    self.text_failed(&id, field, error);
                    self.drop_queued(&id, field);
                }
                TodoOutcome::Attachment { .. } | TodoOutcome::UndoStale { .. } => {}
            },
            Asked::Act { id, did, undo, hid, reopens, branch } => match outcome {
                TodoOutcome::Saved { receipt, .. } => {
                    // One that left is off the list by now; one given a sub-todo meanwhile stays, ticked, over it.
                    if hid {
                        self.unhide(&id);
                    }
                    if branch {
                        self.own_branch(&id)
                    } else {
                        self.own_change(&id)
                    }
                    // Its row went under a folded parent, or somewhere else in the list.
                    let moved = branch || self.list.index().is_none();
                    if moved && self.selected_id() == Some(id.as_str()) && self.list.listed().shown.contains(&id) {
                        self.select_listed(&id);
                    }
                    let receipt = receipt.filter(|_| undo);
                    self.say(did.clone(), receipt.is_some());
                    if let Some(receipt) = receipt {
                        self.offer(receipt, did);
                    }
                    if reopens {
                        self.save(&id, Field::Title);
                        self.save(&id, Field::Body);
                    }
                }
                refused => {
                    if hid {
                        self.unhide(&id);
                    }
                    let why = match refused {
                        TodoOutcome::Conflict { current } => {
                            let by = self.theirs(&current, Field::Note).by;
                            format!("Not changed: {by} changed it just now. Look again, then repeat it")
                        }
                        TodoOutcome::Failed { error } => error,
                        _ => return,
                    };
                    self.say_failed(why);
                }
            },
            Asked::Add { more } => self.added(ask, more, outcome),
            Asked::Read { name } => self.files.read(name, outcome),
        }
    }
}
