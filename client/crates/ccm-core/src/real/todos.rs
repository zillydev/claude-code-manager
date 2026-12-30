//! Subscribers receive snapshots and answers on one ordered outbox per connection.
use std::collections::VecDeque;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};

use ccm_domain::Event;
use ccm_domain::backend::todos::*;
use claude_code_manager_core::{store::paths, todos as store};
use store::{Actor, Change, Expected, Target, TodoStore};
use uuid::Uuid;

use super::{client::Shared, signature::Signature};
use crate::{outbox::Outbox, persist::ConfigDir, util::lock};

type Request = (u64, TodoDoneBy, Box<TodoCommand>);
type Pending = (Arc<Shared>, Option<Request>);

pub(super) struct Todos {
    store: TodoStore,
    paths: [PathBuf; 2],
    seen: Mutex<Seen>,
    lane: Mutex<Option<VecDeque<Pending>>>,
}

#[derive(Default)]
struct Seen {
    queued: bool,
    signature: Option<[Signature; 2]>,
    doc: TodosDoc,
    subscribers: Vec<Weak<Outbox>>,
}

impl Todos {
    pub(super) fn new(dir: &ConfigDir) -> Self {
        Self {
            store: TodoStore::new(dir.path()),
            paths: [paths::todos_json(dir.path()), dir.registry_json()],
            seen: Mutex::default(),
            lane: Mutex::default(),
        }
    }
}

impl Shared {
    pub(super) fn poll_todos(self: &Arc<Self>) {
        // A CLI or an archive can hold the file lock. Neither a read nor a wait for its publication belongs on the poller.
        let Ok(mut seen) = self.todos.seen.try_lock() else { return };
        if seen.queued
            || seen.subscribers.is_empty()
            || (seen.doc.error.is_none() && seen.signature == Some(self.todos.paths.each_ref().map(|p| Signature::of(p))))
        {
            return;
        }
        seen.queued = true;
        drop(seen);
        self.off_worker("ccm-todos-read", |client| {
            let mut seen = lock(&client.todos.seen);
            seen.queued = false;
            client.publish_todos(&mut seen, false);
        });
    }

    pub(super) fn sync_todos(&self, subscribe: bool) -> bool {
        self.publish_todos(&mut lock(&self.todos.seen), subscribe)
    }

    fn publish_todos(&self, seen: &mut Seen, subscribe: bool) -> bool {
        seen.subscribers.retain(|s| s.strong_count() > 0);
        if subscribe {
            let client = Arc::downgrade(&self.outbox);
            if !seen.subscribers.iter().any(|s| s.ptr_eq(&client)) {
                seen.subscribers.push(client);
            }
        } else if seen.subscribers.is_empty() {
            return true;
        }
        let signature = self.todos.paths.each_ref().map(|p| Signature::of(p));
        let mut publish = false;
        if subscribe || seen.signature != Some(signature) || seen.doc.error.is_some() {
            let doc = match self.todos.store.snapshot() {
                Ok(items) => TodosDoc { items: items.into_iter().map(item).collect(), error: None },
                Err(e) => TodosDoc { items: seen.doc.items.clone(), error: Some(format!("{e:#}")) },
            };
            publish = seen.signature.is_none() || seen.doc != doc;
            seen.signature = Some(signature);
            seen.doc = doc;
        }
        if publish {
            for out in seen.subscribers.iter().filter_map(Weak::upgrade) {
                out.push([Event::Todos(seen.doc.clone())]);
            }
        } else if subscribe {
            self.push([Event::Todos(seen.doc.clone())]);
        }
        seen.doc.error.is_none()
    }

    pub(super) fn todos_command(self: &Arc<Self>, request: Option<Request>) {
        let mut lane = lock(&self.todos.lane);
        if let Some(queue) = lane.as_mut() {
            queue.push_back((self.clone(), request));
            return;
        }
        *lane = Some(VecDeque::new());
        drop(lane);
        let first = (self.clone(), request);
        self.off_worker("ccm-todos", move |shared| {
            let mut next = Some(first);
            while let Some((client, request)) = next {
                if let Some((ask, actor, command)) = request {
                    let mut outcome = execute(&shared.todos.store, actor, *command).unwrap_or_else(|error| TodoOutcome::Failed { error });
                    if !client.sync_todos(true) && matches!(outcome, TodoOutcome::Saved { .. }) {
                        outcome =
                            TodoOutcome::Failed { error: "Write committed but reload failed. Check the backlog before retrying.".into() };
                    }
                    client.push([Event::TodoResult { ask, outcome }]);
                } else {
                    client.sync_todos(true);
                }
                let mut lane = lock(&shared.todos.lane);
                next = lane.as_mut().and_then(VecDeque::pop_front);
                if next.is_none() {
                    *lane = None;
                }
            }
        });
    }
}

fn by(actor: Actor) -> TodoDoneBy {
    TodoDoneBy { workspace: actor.workspace.map(|v| v.to_string()), session: actor.session }
}

fn item(t: store::TodoView) -> TodoItem {
    TodoItem {
        id: t.id,
        parent: t.parent,
        space: t.space,
        repo: t.repo.map(|v| v.to_string()),
        workspace: t.workspace.map(|v| v.to_string()),
        workspace_name: t.workspace_name,
        repo_name: t.repo_name,
        updated_at_ms: t.updated_at.timestamp_millis(),
        updated_by: t.updated_by.map(by),
        revision: t.revision.to_string(),
        done_at_ms: t.done_at.map(|v| v.timestamp_millis()),
        done_by: t.done_by.map(by),
        completion: t.completion.map(|v| v.to_string()),
        title: t.title,
        body: t.body,
        tags: t.tags,
        blocked_by: t.blocked_by,
        unmet_blockers: t.unmet_blockers,
        blocks: t.blocks,
        claimed_by: t.claimed_by.map(|c| TodoClaim {
            workspace: c.workspace.to_string(),
            session: c.session,
            at_ns: c.at.timestamp_nanos_opt().unwrap_or(i64::MAX),
        }),
        claimed_by_name: t.claimed_by_name,
        stale: t.claim_state == Some("stale"),
        notes: t.notes.into_iter().map(|n| TodoNote { author: n.author.map(by), at_ms: n.at.timestamp_millis(), text: n.text }).collect(),
        attachments: t.attachments.into_iter().map(|a| TodoAttachment { name: a.name, display_name: a.display_name }).collect(),
        created_at_ms: t.created_at.timestamp_millis(),
    }
}

fn uuid(value: &str) -> Result<Uuid, String> {
    Uuid::parse_str(value).map_err(|e| e.to_string())
}
fn target(scope: &TodoScope) -> Result<Target, String> {
    Ok(match scope {
        TodoScope::All => return Err("Choose a space, repository or workspace.".into()),
        TodoScope::Space(s) => Target::Space(s.clone()),
        TodoScope::Repo(id) => Target::Repo(uuid(id)?),
        TodoScope::Workspace(id) => Target::Workspace(uuid(id)?),
    })
}

fn claim(c: &TodoClaim) -> Result<store::Claim, String> {
    Ok(store::Claim { workspace: uuid(&c.workspace)?, session: c.session.clone(), at: chrono::DateTime::from_timestamp_nanos(c.at_ns) })
}

fn execute(store: &TodoStore, actor: TodoDoneBy, command: TodoCommand) -> Result<TodoOutcome, String> {
    use TodoCommand::*;
    let actor = Actor { workspace: actor.workspace.as_deref().map(uuid).transpose()?, session: actor.session };
    let mut expected = Expected::default();
    let holder;
    let (id, change) = match &command {
        Add { scope, parent, title, body, tags, after, claim } => {
            let t = store
                .add(store::NewTodo {
                    title,
                    body: body.clone(),
                    tags,
                    after,
                    attachments: &[],
                    claim: *claim,
                    parent: parent.clone(),
                    target: if parent.is_some() && *scope == TodoScope::All { None } else { Some(target(scope)?) },
                    actor,
                })
                .map_err(|e| format!("{e:#}"))?;
            return Ok(TodoOutcome::Saved { id: t.id, receipt: None, skipped_claim: false });
        }
        Rm { id } => {
            store.rm(id).map_err(|e| format!("{e:#}"))?;
            return Ok(TodoOutcome::Saved { id: id.clone(), receipt: None, skipped_claim: false });
        }
        ReadAttachment { id, name } => return read_attachment(store, id, name),
        EditTitle { id, base, title } => {
            expected.title = Some(base);
            (id, Change::Edit { title: Some(title), body: None, add: &[], remove: &[] })
        }
        EditBody { id, base, body } => {
            expected.body = Some(base.as_deref());
            (id, Change::Edit { title: None, body: Some(body), add: &[], remove: &[] })
        }
        SetTags { id, base, tags } => {
            expected.tags = Some(base);
            (id, Change::SetTags(tags))
        }
        Note { id, text } => (id, Change::Note(text)),
        Block { id, after } => (id, Change::Block(after)),
        Unblock { id, blocker } => (id, Change::Unblock(blocker)),
        Claim { id, base, force } => {
            holder = base.as_ref().map(claim).transpose()?;
            expected.claim = Some(holder.as_ref());
            (id, Change::Claim { force: *force })
        }
        Release { id, base } => {
            holder = Some(claim(base)?);
            expected.claim = Some(holder.as_ref());
            (id, Change::Unclaim)
        }
        Reparent { id, parent } => (id, Change::Reparent(parent.clone())),
        Move { id, revision, scope } => {
            expected.revision = Some(uuid(revision)?);
            (id, Change::Move(target(scope)?))
        }
        ArchiveMove { id, revision, workspace } => {
            expected.revision = Some(uuid(revision)?);
            expected.workspace = Some(Some(uuid(workspace)?));
            (id, Change::ArchiveMove(uuid(workspace)?))
        }
        Done { id, revision } => {
            expected.revision = Some(uuid(revision)?);
            (id, Change::Done)
        }
        Reopen { id, revision } => {
            expected.revision = Some(uuid(revision)?);
            (id, Change::Reopen)
        }
        AttachBytes { id, name, bytes } => {
            if bytes.len() > MAX_ATTACHMENT_BYTES {
                return Err("Attachment too large".into());
            }
            (id, Change::AttachBytes { name, bytes })
        }
        Detach { id, name } => (id, Change::Detach(name)),
        Undo(receipt) => {
            let undo = serde_json::from_str(&receipt.0).map_err(|e| e.to_string())?;
            return match store.undo(&undo, actor) {
                Ok(m) => saved(m),
                Err(e) => match e.downcast::<store::StaleUndo>() {
                    Ok(stale) => Ok(TodoOutcome::UndoStale { id: stale.id }),
                    Err(e) => Err(format!("{e:#}")),
                },
            };
        }
    };
    match store.conditional(id, actor, change, expected) {
        Ok(m) => saved(m),
        Err(e) => match e.downcast::<store::Conflict>() {
            Ok(c) => Ok(TodoOutcome::Conflict { current: Box::new(item(*c.0)) }),
            Err(e) => Err(format!("{e:#}")),
        },
    }
}

fn saved(m: store::Mutation) -> Result<TodoOutcome, String> {
    let receipt = m.receipt.map(|v| serde_json::to_string(&v).map(UndoReceipt)).transpose().map_err(|e| e.to_string())?;
    Ok(TodoOutcome::Saved { id: m.item.id, receipt, skipped_claim: m.skipped_claim })
}

fn read_attachment(store: &TodoStore, id: &str, name: &str) -> Result<TodoOutcome, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let t = store.show(id).map_err(|e| format!("{e:#}"))?;
    let blob = t.attachments.into_iter().find(|a| a.name == name).ok_or("Attachment missing")?;
    let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(blob.path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_ATTACHMENT_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_ATTACHMENT_BYTES {
        return Err("Attachment too large".into());
    }
    Ok(TodoOutcome::Attachment { id: t.id, name: name.into(), bytes })
}
