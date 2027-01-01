//! Every fork, a window's and `ccm session fork`'s: the copy itself, then what it takes along that no CLI's file holds (its
//! source's tags, its pinned images, a name).

use std::sync::Arc;

use ccm_domain::{Event, SessionId};

use crate::driver::{NativeCall, NativeDone};
use crate::store::SessionFile;
use crate::util::lock;

use super::HostEngine;
use super::client::Shared;
use super::media::MediaJob;
use super::worker::Title;

/// A session to copy up to and including `point`, a turn's `fork_uuid`.
#[derive(Clone, Debug)]
pub struct ForkAsk {
    pub file: SessionFile,
    pub point: String,
    /// What the copy goes on with, for a CLI whose fork takes it.
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The copy's alias.
    pub name: Option<String>,
}

/// A session a fork made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    pub session: SessionId,
    /// What the copy lacks or had to repair, for whoever asked to hear.
    pub repairs: Vec<String>,
}

/// Forks on the caller's own thread, which a CLI's fork may hold for `timing::ONE_SHOT`.
#[derive(Clone)]
pub struct Forker(Arc<Shared>);

impl HostEngine {
    pub fn forker(&self) -> Forker {
        Forker(Arc::clone(&self.shared))
    }
}

impl Forker {
    pub fn fork(&self, ask: &ForkAsk) -> Result<Made, String> {
        let _pending = self.0.work();
        self.0.make_fork(ask)
    }
}

impl Shared {
    /// Answers a window's `Command::Fork`, off the worker where the session's CLI makes the copy.
    pub(super) fn fork(self: &Arc<Self>, session: &SessionId, at_message: &str, ask: u64) {
        let from = session.clone();
        let answer = move |shared: &Shared, made: Result<Made, String>| {
            let made = made.map(|made| {
                made.repairs.iter().for_each(|repair| eprintln!("ccm-core: fork of {from}: {repair}"));
                made.session
            });
            shared.push([Event::Forked { from, ask, made }]);
        };
        let Some(row) = self.row(session) else { return answer(self, Err(format!("no session {session} is listed"))) };
        let ask = ForkAsk { file: SessionFile::from(&row), point: at_message.to_owned(), model: None, effort: None, name: None };
        if row.provider.forks_natively() {
            return self.off_worker("ccm-native-fork", move |shared| answer(shared, shared.make_fork(&ask)));
        }
        answer(self, self.make_fork(&ask));
    }

    /// Makes the copy and lists it, so whoever asked can open it at once.
    fn make_fork(&self, ask: &ForkAsk) -> Result<Made, String> {
        let mut made = self.copy(ask)?;
        let (from, to) = (&ask.file.id, &made.session);
        match self.meta.fork(from, to, ask.name.as_deref()) {
            Ok(stored) if stored.doc.sessions.contains_key(to.as_str()) => {
                self.broadcast.push([Event::Meta { rev: stored.rev, doc: stored.doc }]);
            }
            Ok(_) => {}
            // The copy exists by now: failing here would lose its id.
            Err(e) => made.repairs.push(format!("its name and tags were not saved: {e}")),
        }
        if ask.name.is_none() {
            lock(&self.titles).insert(made.session.clone(), Title::Armed);
        }
        self.refresh(false);
        self.media_jobs.send(MediaJob::CopyFork { from: from.clone(), to: made.session.clone() }).ok();
        Ok(made)
    }

    fn copy(&self, ask: &ForkAsk) -> Result<Made, String> {
        let ForkAsk { file, point, model, effort, .. } = ask;
        if !file.provider.forks_natively() {
            return self.store.fork(file, point).map(|made| Made { session: made.session, repairs: made.repairs });
        }
        let call = NativeCall::Fork { session: file.id.clone(), point: point.clone(), model: model.clone(), effort: effort.clone() };
        match self.hosts.native(file.provider, call)? {
            NativeDone::Forked(session) => Ok(Made { session, repairs: Vec::new() }),
            NativeDone::Archived => Err("the CLI archived instead of forking".to_owned()),
        }
    }
}
