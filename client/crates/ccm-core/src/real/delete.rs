//! A refused session protects its selected worker family before idle hosts close and again before any files move.
//! Only permanent Agy deletions discard metadata and ancestry.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use ccm_domain::backend::chat::ChatCommand;
use ccm_domain::{Command, Event, Provider, SessionId};

use crate::driver::NativeCall;
use crate::hosts::Reservation;
use crate::store::{Deleted, SessionFile};
use crate::timing;

use super::client::Shared;

/// Why a busy session is not deleted.
pub const BUSY: &str = "its CLI is working or waiting for you; stop it first";

/// Only edges with both ends in this request connect two selections.
fn refused_family(reserved: &Reservation, parents: &BTreeMap<String, String>) -> BTreeSet<SessionId> {
    let refused = reserved.refused.iter().map(|(id, _)| id);
    let requested: BTreeMap<_, _> = reserved.sessions.iter().chain(refused.clone()).map(|id| (id.as_str(), id)).collect();
    let mut neighbors: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for &child in requested.values() {
        if let Some(&parent) = parents.get(child.as_str()).and_then(|p| requested.get(p.as_str())) {
            neighbors.entry(child).or_default().push(parent);
            neighbors.entry(parent).or_default().push(child);
        }
    }
    let mut pending: Vec<_> = refused.collect();
    let mut blocked = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if blocked.insert(id.clone())
            && let Some(related) = neighbors.get(id)
        {
            pending.extend(related);
        }
    }
    blocked
}

impl Shared {
    fn exclude_refused(&self, reserved: &mut Reservation, files: &mut Vec<SessionFile>) {
        if reserved.refused.is_empty() || reserved.sessions.is_empty() {
            return;
        }
        let (mut blocked, reason) = match self.parents.load() {
            Ok(parents) => (refused_family(reserved, &parents), "another session in this worker group could not be deleted".to_owned()),
            Err(error) => (reserved.sessions.iter().cloned().collect(), format!("could not check worker groups: {error}")),
        };
        reserved.release(&blocked);
        files.retain(|file| !blocked.contains(&file.id));
        for (id, _) in &reserved.refused {
            blocked.remove(id);
        }
        reserved.refused.extend(blocked.into_iter().map(|id| (id, reason.clone())));
    }

    pub(super) fn delete(self: &Arc<Self>, mut reserved: Reservation) {
        let mut files = Vec::new();
        for session in &reserved.sessions {
            let Some(row) = self.row(session) else {
                reserved.refused.push((session.clone(), format!("no session {session} is listed")));
                continue;
            };
            files.push(SessionFile::from(&row));
        }
        self.exclude_refused(&mut reserved, &mut files);
        let mut closing = Vec::new();
        for session in &reserved.sessions {
            if let Some(host) = self.hosts.activity().iter().find(|a| a.session == *session) {
                let window = host.window.clone().unwrap_or_default();
                let close = Command::Chat { session: session.clone(), window, command: ChatCommand::Close { force: false } };
                self.hosts.handle(close);
                closing.push(session.clone());
            }
        }
        let deadline = Instant::now() + timing::HOST_END;
        let lingering = self.hosts.wait_gone(&closing, deadline);
        // A closed host's `Exit` can still wait in the host queue; the answer follows it, natively archived ones too.
        if !closing.is_empty() && !self.stopping() {
            self.host_barrier(deadline);
        }
        if !lingering.is_empty() {
            reserved.refused.extend(lingering.into_iter().map(|id| (id, "its CLI did not exit in time".to_owned())));
            self.exclude_refused(&mut reserved, &mut files);
        }
        let (native, files): (Vec<SessionFile>, Vec<SessionFile>) = files.into_iter().partition(|f| f.provider.forks_natively());
        let mut deleted = self.store.delete(&files);
        deleted.refused.splice(0..0, std::mem::take(&mut reserved.refused));
        let gone_agy: Vec<SessionId> =
            files.iter().filter(|f| f.provider == Provider::Agy && deleted.sessions.contains(&f.id)).map(|f| f.id.clone()).collect();
        if let Err(error) = self.parents.forget(&gone_agy) {
            deleted.warnings.push(format!("could not forget spawn parents: {error}"));
        }
        if let Err(error) = self.forget_meta(&gone_agy) {
            deleted.warnings.push(format!("the deleted sessions' tags and notes stay: {error}"));
        }
        if native.is_empty() {
            drop(reserved);
            return self.deleted(deleted);
        }
        self.off_worker("ccm-native-archive", move |shared| {
            for file in native {
                match shared.hosts.native(file.provider, NativeCall::Archive { session: file.id.clone() }) {
                    Ok(_) => deleted.sessions.push(file.id),
                    Err(why) => deleted.refused.push((file.id, why)),
                }
            }
            drop(reserved);
            shared.deleted(deleted);
        });
    }

    /// Answers the delete with one `Event::Deleted`, then lists the sessions again. The deleted sessions' handed-back
    /// prompt ids go first.
    fn deleted(&self, mut deleted: Deleted) {
        if let Err(error) = self.returned.forget_sessions(&deleted.sessions) {
            deleted.warnings.push(format!("the deleted sessions' handed-back prompts stay noted: {error}"));
        }
        if let Err(error) = self.media.forget_sessions(&deleted.sessions) {
            deleted.warnings.push(format!("the deleted sessions' archived images stay: {error}"));
        }
        crate::util::lock(&self.titles).retain(|id, _| !deleted.sessions.contains(id));
        self.push([Event::Deleted { sessions: deleted.sessions, refused: deleted.refused, warnings: deleted.warnings }]);
        self.refresh(false);
    }

    /// Drops `sessions`' entries from the stored meta, telling every window when anything went.
    fn forget_meta(&self, sessions: &[SessionId]) -> std::io::Result<()> {
        if sessions.is_empty() {
            return Ok(());
        }
        let stored = self.meta.load()?;
        let mut next = stored.doc.clone();
        next.sessions.retain(|id, _| !sessions.iter().any(|s| s.as_str() == id));
        if next == stored.doc {
            return Ok(());
        }
        let saved = self.meta.save(&stored.doc, next)?;
        self.broadcast.push([Event::Meta { rev: saved.rev, doc: saved.doc }]);
        Ok(())
    }
}
