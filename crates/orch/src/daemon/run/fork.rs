//! `fork`: a copy can take a CLI's whole one-shot run, so each is made on a thread of its own and the loop records it once
//! it is there. The source is only read, so its lock is neither taken nor asked for: it may be live anywhere.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use ccm_core::hosts::{DELETING, Hosts};
use ccm_core::real::{ForkAsk, Forker};
use ccm_core::store::SessionFile;
use ccm_domain::session::SessionId;
use claude_code_manager_core::session::reader::fork::{cut, fork_point};
use claude_code_manager_core::store::paths::Roots;

use super::{Daemon, Msg};
use crate::daemon::disk;
use crate::machine::{ConnId, Forked, Input};
use crate::protocol::Response;

pub(super) struct Ask {
    pub session: String,
    pub at: Option<String>,
    pub before: Option<String>,
    pub name: Option<String>,
    pub parent: Option<String>,
}

struct Job {
    ask: Ask,
    /// Where the daemon runs the source, when it does; its file says only where it began.
    cwd: Option<String>,
    roots: Roots,
    hosts: Hosts,
    forker: Forker,
}

impl Daemon {
    pub(super) fn fork(&mut self, conn: ConnId, mut ask: Ask) {
        if ask.name.as_deref().is_some_and(|n| n.trim().is_empty()) {
            return self.reply(conn, Response::error("the fork's name is blank"), true);
        }
        let known = self.machine.session(&ask.session);
        let cwd = known.map(|s| s.cwd.clone());
        if let Some(s) = known {
            ask.session.clone_from(&s.id);
        }
        let job = Job {
            ask,
            cwd,
            roots: self.roots.clone(),
            hosts: self.host.engine.hosts().clone(),
            forker: self.host.engine.forker(),
        };
        let inbox = self.inbox.clone();
        let started = std::thread::Builder::new()
            .name("ccm-orch-fork".into())
            .spawn(move || {
                // A fork that never reported would keep the daemon for good.
                let made = catch_unwind(AssertUnwindSafe(|| job.run()))
                    .unwrap_or_else(|_| Err("the fork panicked; see the daemon's log".into()));
                inbox
                    .send(Msg::Forked {
                        conn,
                        made: made.map(Box::new),
                    })
                    .ok();
            });
        match started {
            Ok(_) => drop(self.forks.insert(conn)),
            Err(e) => {
                let why = format!("could not start the fork's thread: {e}");
                self.reply(conn, Response::error(why), true);
            }
        }
    }

    /// Recorded whether or not the client still waits: the copy is there either way.
    pub(super) fn forked(&mut self, conn: ConnId, made: Result<Box<Forked>, String>) {
        self.forks.remove(&conn);
        match made {
            Ok(fork) => self.step(Input::Forked { conn, fork }),
            Err(why) => self.reply(conn, Response::error(why), true),
        }
    }
}

impl Job {
    fn run(self) -> Result<Forked, String> {
        let Ask {
            session,
            at,
            before,
            name,
            parent,
        } = self.ask;
        let doc = disk::open(&self.roots, &session)?;
        let cwd = self.cwd.map_or_else(|| disk::folder(&doc), Ok)?;
        self.hosts.admit_session(Path::new(&cwd))?;
        let id = SessionId::new(&doc.session_id).map_err(|e| e.to_string())?;
        if self.hosts.deleting(&id) {
            return Err(DELETING.into());
        }
        let point = cut(&doc, at.as_deref(), before.as_deref())
            .and_then(|cut| fork_point(&doc, cut))
            .map_err(|e| format!("{e:#}"))?;
        let provider = ccm_core::store::provider(doc.provider);
        let file = SessionFile {
            id,
            provider,
            path: doc.path.clone(),
            project: String::new(),
        };
        let made = self.forker.fork(&ForkAsk {
            file,
            point: point.point,
            model: point.model.clone(),
            effort: point.effort.clone(),
            name,
        })?;
        let last = &doc.turns[point.last];
        Ok(Forked {
            session: made.session.as_str().to_owned(),
            from: doc.session_id.clone(),
            provider,
            cwd,
            model: point.model,
            effort: point.effort,
            parent,
            turn: last.n,
            turn_id: last.addr(),
            repairs: made.repairs,
        })
    }
}
