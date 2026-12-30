//! Each window follows a compact local projection and owns its acknowledged Undo receipts.
use super::{Data, Registry, Shared, WindowEvent, WindowKey, lock};
use crate::state::{Versions, display_name};
use ccm_domain::backend::{Config, ProjectsDoc, todos::*};
use ccm_domain::{Command, MachineId, SessionState};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Default)]
pub struct TodoCatalog {
    seen: Versions,
    pub doc: Arc<TodosDoc>,
    pub projects: Arc<ProjectsDoc>,
    pub settings: Option<Arc<Config>>,
    /// The listed sessions a todo names, by id: what each goes by and, for a claim's, what it does now.
    pub sessions: BTreeMap<String, Named>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    pub state: Option<SessionState>,
}

impl TodoCatalog {
    pub fn revision(&self) -> u64 {
        self.seen.todos
    }

    /// The session list is in: one it lacks is gone, not late.
    pub fn sessions_listed(&self) -> bool {
        self.seen.sessions > 0
    }

    pub fn refresh(&mut self, shared: &Shared) -> bool {
        let data = lock(&shared.catalog);
        let v = data.versions;
        let prev = self.seen;
        self.seen = v;
        let mut changed = v.todos != prev.todos || v.projects != prev.projects || v.settings != prev.settings;
        if changed {
            self.doc = data.todos.clone();
            self.projects = data.projects.clone();
            self.settings = data.settings.clone();
        }
        if v.todos != prev.todos || v.activity != prev.activity || v.sessions != prev.sessions || v.meta != prev.meta {
            let names = self.named(&data);
            changed |= names != self.sessions;
            self.sessions = names;
        }
        changed
    }

    fn named(&self, data: &Data) -> BTreeMap<String, Named> {
        let Some(local) = data.docs_of(&MachineId::Local) else { return BTreeMap::new() };
        let items = || self.doc.items.iter();
        let claiming: BTreeSet<&str> = items().filter_map(|i| i.claimed_by.as_ref()?.session.as_deref()).collect();
        let acting = items().flat_map(|i| i.done_by.iter().chain(&i.updated_by).chain(i.notes.iter().filter_map(|n| n.author.as_ref())));
        let wanted: BTreeSet<&str> = acting.filter_map(|by| by.session.as_deref()).chain(claiming.iter().copied()).collect();
        if wanted.is_empty() {
            return BTreeMap::new();
        }
        let listed = local.rows.iter().filter(|r| wanted.contains(r.id.as_str()));
        let mut names: BTreeMap<String, Named> = listed
            .map(|r| {
                // What a session does is shown on claims alone, so any other's turn redraws no Todos window.
                let state = claiming.contains(r.id.as_str()).then(|| data.shown_state(r));
                (r.id.to_string(), Named { name: display_name(r, local.meta.sessions.get(r.id.as_str())).0, state })
            })
            .collect();
        // One the list does not hold yet.
        for active in local.activity.iter().filter(|a| claiming.contains(a.session.as_str())) {
            names.entry(active.session.to_string()).or_insert_with(|| Named { name: "New session".to_owned(), state: Some(active.state) });
        }
        names
    }
}

pub(super) struct Pending {
    pub window: WindowKey,
    undo: Option<UndoReceipt>,
}

impl Shared {
    pub fn ask_todo(&self, key: &WindowKey, actor: TodoDoneBy, command: TodoCommand) -> u64 {
        let ask = self.next_number();
        let undo = if let TodoCommand::Undo(receipt) = &command { Some(receipt.clone()) } else { None };
        lock(&self.registry).todos.insert(ask, Pending { window: key.clone(), undo });
        self.send_on(&MachineId::Local, Command::Todo { ask, actor, command: Box::new(command) });
        ask
    }

    pub fn todo_undo(&self, key: &WindowKey) -> Option<UndoReceipt> {
        lock(&self.registry).windows.get(key)?.undo.last().cloned()
    }

    pub fn todos_since(&self, seen: u64) -> Option<(u64, Arc<TodosDoc>)> {
        let data = lock(&self.catalog);
        (data.versions.todos != seen).then(|| (data.versions.todos, data.todos.clone()))
    }
}

impl Registry {
    pub(super) fn todo_result(&mut self, ask: u64, outcome: TodoOutcome) -> Option<(WindowKey, WindowEvent)> {
        let Pending { window, undo } = self.todos.remove(&ask)?;
        let slot = self.windows.get_mut(&window)?;
        if let Some(undone) = undo
            && matches!(outcome, TodoOutcome::Saved { .. } | TodoOutcome::UndoStale { .. })
            && let Some(i) = slot.undo.iter().rposition(|r| r == &undone)
        {
            slot.undo.remove(i);
        }
        if let TodoOutcome::Saved { receipt: Some(receipt), .. } = &outcome {
            slot.undo.push(receipt.clone());
        }
        Some((window, WindowEvent::TodoResult { ask, outcome }))
    }
}
