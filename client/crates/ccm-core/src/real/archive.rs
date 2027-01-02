//! Archiving a session: what refuses it, and what goes with the mark (its idle CLI ends, its replies read as read). The
//! poller takes the mark off once the session works or takes a turn again, whoever started it.

use std::collections::{BTreeMap, BTreeSet};
use std::io;

use ccm_domain::archive::{FAILURE, WORKING, archived, holds, stamp};
use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::chat::{ChatCommand, HostPhase};
use ccm_domain::backend::meta::{MetaCommand, MetaDoc, SessionMeta};
use ccm_domain::workers::{Owner, WorkerGraph};
use ccm_domain::{Command, Event, SessionId, SessionRow, SessionState};

use crate::persist::Stored;
use crate::util::lock;

use super::HostEngine;
use super::client::Shared;

/// What every session does now, with the workers that hide and show with it.
struct Standing<'a> {
    meta: &'a MetaDoc,
    rows: BTreeMap<&'a SessionId, &'a SessionRow>,
    graph: WorkerGraph,
    /// The sessions at work themselves, and those a worker at work hangs from.
    working: BTreeSet<SessionId>,
}

impl<'a> Standing<'a> {
    fn new(rows: &'a [SessionRow], activity: &[SessionActivity], parents: &BTreeMap<String, String>, meta: &'a MetaDoc) -> Standing<'a> {
        let graph = WorkerGraph::new(rows, meta);
        let rows: BTreeMap<&SessionId, &SessionRow> = rows.iter().map(|r| (&r.id, r)).collect();
        let hosted = activity.iter().filter(|a| a.state.is_busy() || a.phase == HostPhase::Starting).map(|a| &a.session);
        let busy = hosted.chain(rows.values().filter(|r| r.state != SessionState::Idle).map(|r| &r.id));
        let mut working = BTreeSet::new();
        for id in busy {
            // A worker just spawned has no row yet, and so no place in the graph: its edge leads to one that does.
            let mut at = id.clone();
            let mut seen = BTreeSet::new();
            while !rows.contains_key(&at) && seen.insert(at.clone()) {
                let Some(parent) = parents.get(at.as_str()).and_then(|p| SessionId::new(p.clone()).ok()) else { break };
                at = parent;
            }
            working.extend([id.clone(), graph.owner_of(&at).map_or(at, |owner| owner.id().clone())]);
        }
        Standing { meta, rows, graph, working }
    }

    fn workers(&self, id: &SessionId) -> Vec<SessionId> {
        self.graph.descendants(&Owner::Session(id.clone()))
    }

    fn works(&self, id: &SessionId) -> bool {
        self.working.contains(id) || self.rows.get(id).is_some_and(|row| holds(self.meta.sessions.get(id.as_str()), row))
    }

    /// The mark that archives `id` with the workers that hide with it.
    fn stamp(&self, id: &SessionId, now_ms: i64) -> u64 {
        let group = self.workers(id);
        stamp(now_ms, group.iter().chain([id]).filter_map(|id| self.rows.get(id).copied()))
    }

    fn refusal(&self, id: &SessionId) -> Option<String> {
        if let Some(owner) = self.graph.owner_of(id).filter(|_| self.graph.is_attached(id)) {
            return Some(format!("it is a worker of {} and hides with it", owner.id()));
        }
        self.works(id).then(|| WORKING.to_owned())
    }
}

impl Shared {
    /// Archives the `sessions` nothing holds (`whole`: all of them or none), each as of `sent_ms` or, with none, of now and
    /// the newest turn it or a worker under it has; what the file then holds, and each session refused with why.
    fn archive(&self, sessions: &[SessionId], sent_ms: Option<u64>, whole: bool) -> io::Result<(Stored, Vec<(SessionId, String)>)> {
        // A prompt written since the last poll counts, and a poll that began before it must not undo this look.
        let _tick = lock(&self.tick_lock);
        self.probe();
        self.refresh(false);
        let sessions: Vec<SessionId> = sessions.iter().map(|id| self.hosts.current(id)).collect();
        let (rows, activity, before) = (self.shown_rows(), self.hosts.activity(), self.meta.load()?);
        let parents = self.parents.load()?;
        let standing = Standing::new(&rows, &activity, &parents, &before.doc);
        let (mut free, mut refused) = (BTreeMap::new(), Vec::new());
        for id in sessions {
            match standing.refusal(&id) {
                Some(why) => refused.push((id, why)),
                None => {
                    let at = sent_ms.unwrap_or_else(|| standing.stamp(&id, self.now_ms()));
                    free.insert(id, at);
                }
            }
        }
        if free.is_empty() || whole && !refused.is_empty() {
            return Ok((before, refused));
        }
        let stored = self.meta.archive(&free)?;
        for id in free.keys() {
            if let Some(row) = standing.rows.get(id) {
                let seen = self.outside(&mut lock(&self.status)).seen_ms(row);
                self.viewed(id.clone(), seen);
            }
            for id in standing.workers(id).iter().chain([id]) {
                if let Some(host) = activity.iter().find(|a| a.session == *id) {
                    let window = host.window.clone().unwrap_or_default();
                    self.hosts.handle(Command::Chat { session: id.clone(), window, command: ChatCommand::CloseIdle });
                }
            }
        }
        Ok((stored, refused))
    }

    fn unarchive(&self, sessions: &[SessionId]) -> io::Result<Stored> {
        let sessions = sessions.iter().map(|id| self.hosts.current(id)).collect();
        self.meta.apply(MetaCommand::SetArchived { sessions, at_ms: None })
    }

    /// Answers a window's `MetaCommand::SetArchived`: the document as stored, which takes back what the window showed of a
    /// refused session, then why.
    pub(super) fn archive_asked(&self, sessions: &[SessionId], at_ms: Option<u64>) {
        let done = match at_ms {
            Some(_) => self.archive(sessions, at_ms, false),
            None => self.unarchive(sessions).map(|stored| (stored, Vec::new())),
        };
        let (stored, refused) = match done {
            Ok(done) => done,
            Err(error) => return self.failed("meta", error.to_string()),
        };
        self.push([Event::Meta { rev: stored.rev, doc: stored.doc }]);
        let name = |id: &SessionId| self.listed(id).map_or_else(|| id.to_string(), |row| row.title);
        let lines: Vec<String> = refused.iter().map(|(id, why)| format!("“{}” was not archived: {why}", name(id))).collect();
        if !lines.is_empty() {
            self.failed(FAILURE, lines.join("\n"));
        }
    }

    /// Takes the mark off every archived session that works or has taken a turn since, and tells every window; the meta as
    /// it then stands.
    pub(super) fn resurface(&self) -> MetaDoc {
        let meta = match self.meta.load() {
            Ok(stored) => stored.doc,
            Err(err) => {
                eprintln!("ccm-core: reading {}: {err}", self.meta.path().display());
                return MetaDoc::default();
            }
        };
        if meta.sessions.values().all(|m| m.archived_at_ms.is_none()) {
            return meta;
        }
        let (rows, activity) = (self.shown_rows(), self.hosts.activity());
        let parents = self.parents.load().unwrap_or_else(|err| {
            eprintln!("ccm-core: loading spawn parents: {err}");
            BTreeMap::new()
        });
        let standing = Standing::new(&rows, &activity, &parents, &meta);
        // A session at work may not be listed yet.
        let back =
            |id: &SessionId, own: &SessionMeta| standing.works(id) || standing.rows.get(id).is_some_and(|row| !archived(Some(own), row));
        let back: BTreeMap<String, u64> = meta
            .sessions
            .iter()
            .filter_map(|(id, own)| Some((id, own, own.archived_at_ms?)))
            .filter(|(id, own, _)| SessionId::new(id.as_str()).is_ok_and(|id| back(&id, own)))
            .map(|(id, _, at)| (id.clone(), at))
            .collect();
        if back.is_empty() {
            return meta;
        }
        match self.meta.resurface(&back) {
            Ok(stored) => {
                self.broadcast.push([Event::Meta { rev: stored.rev, doc: stored.doc.clone() }]);
                stored.doc
            }
            Err(err) => {
                eprintln!("ccm-core: bringing archived sessions back: {err}");
                meta
            }
        }
    }
}

impl HostEngine {
    /// `ccm session archive` and `unarchive`: all of `sessions` or, when anything holds one, none, each named with why.
    pub fn set_archived(&self, sessions: &[SessionId], archived: bool) -> Result<(), String> {
        let shared = &self.shared;
        let done =
            if archived { shared.archive(sessions, None, true) } else { shared.unarchive(sessions).map(|stored| (stored, Vec::new())) };
        let (stored, refused) = done.map_err(|e| e.to_string())?;
        if !refused.is_empty() {
            let lines: Vec<String> = refused.iter().map(|(id, why)| format!("session {id} was not archived: {why}")).collect();
            return Err(lines.join("\n"));
        }
        shared.broadcast.push([Event::Meta { rev: stored.rev, doc: stored.doc }]);
        Ok(())
    }
}
