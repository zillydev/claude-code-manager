//! `Command::Delete`: a session whose host is busy is refused, never closed; an idle host is closed and awaited first,
//! so no CLI writes into a trashed file or holds an Agy conversation open, and Codex archives a thread no host of this
//! app holds, on a thread of its own so its one-shot runs hold up no later command. Claude sessions go to the root's trash and Codex's to its archive (the user can restore either, so their
//! meta stays); Agy ones are deleted for good unless an `agy` holds them, and their meta goes with them.

use std::sync::Arc;
use std::time::Instant;

use ccm_domain::backend::chat::ChatCommand;
use ccm_domain::{Command, Event, Provider, SessionId};

use crate::driver::NativeCall;
use crate::store::{Deleted, SessionFile};
use crate::timing;

use super::client::Shared;

/// Why a busy session is not deleted.
pub const BUSY: &str = "its CLI is working or waiting for you; stop it first";

impl Shared {
    pub(super) fn delete(self: &Arc<Self>, mut reserved: crate::hosts::Reservation) {
        let mut refused = std::mem::take(&mut reserved.refused);
        let mut closing = Vec::new();
        let mut files = Vec::new();
        for session in &reserved.sessions {
            let Some(row) = self.row(session) else {
                refused.push((session.clone(), format!("no session {session} is listed")));
                continue;
            };
            if let Some(host) = self.hosts.activity().iter().find(|a| a.session == *session) {
                let window = host.window.clone().unwrap_or_default();
                let close = Command::Chat { session: session.clone(), window, command: ChatCommand::Close { force: false } };
                self.hosts.handle(close);
                closing.push(session.clone());
            }
            files.push(SessionFile::from(&row));
        }
        let deadline = Instant::now() + timing::HOST_END;
        let lingering = self.hosts.wait_gone(&closing, deadline);
        // A closed host's `Exit` can still wait in the host queue; the answer follows it, natively archived ones too.
        if !closing.is_empty() && !self.stopping() {
            self.host_barrier(deadline);
        }
        files.retain(|f| {
            let stays = lingering.contains(&f.id);
            if stays {
                refused.push((f.id.clone(), "its CLI did not exit in time".to_owned()));
            }
            !stays
        });
        let (native, files): (Vec<SessionFile>, Vec<SessionFile>) = files.into_iter().partition(|f| f.provider.forks_natively());
        let mut deleted = self.store.delete(&files);
        deleted.refused.splice(0..0, refused);
        let gone_agy: Vec<SessionId> =
            files.iter().filter(|f| f.provider == Provider::Agy && deleted.sessions.contains(&f.id)).map(|f| f.id.clone()).collect();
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
