//! A watcher keeps its token while the socket changes. Only events between detach and resubscribe need replay.

use super::{Daemon, Reduce, Reply};
use crate::machine::{ConnId, Entry, Session, session::state_name};
use crate::protocol::{Response, WatchKind, WatchLine, line};
use ccm_core::persist::{tmp_path, write_via};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Default, Serialize, Deserialize)]
struct Handoff {
    sessions: BTreeMap<String, Session>,
    reduce: Reduce,
    gap: Gap,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Gap {
    pending: BTreeMap<String, usize>,
    lines: Vec<WatchLine>,
    #[serde(skip)]
    expires: Option<Instant>,
}

impl Gap {
    pub(super) fn record(&mut self, session: &str, at_ms: u64, entry: &Entry) {
        if self.pending.is_empty() {
            return;
        }
        if self.expires.is_some_and(|at| Instant::now() >= at) {
            *self = Self::default();
            return;
        }
        let (kind, text) = match entry {
            Entry::State { state } => (WatchKind::State, state_name(*state).to_owned()),
            Entry::Reply { text } => (WatchKind::Reply, text.clone()),
            Entry::Note { text } => (WatchKind::Note, text.clone()),
            Entry::Card { text } => (WatchKind::Card, text.clone()),
            Entry::Tool { name } => (WatchKind::Tool, name.clone()),
            Entry::Step { label } => (WatchKind::Step, label.clone()),
            _ => return,
        };
        self.lines.push(WatchLine {
            at_ms,
            session: session.into(),
            kind,
            text,
        });
    }
}

impl Daemon {
    pub(super) fn subscribe(
        &mut self,
        conn: ConnId,
        token: String,
        sessions: &[String],
        tools_only: bool,
    ) {
        if let Some(offset) = self.gap.pending.remove(&token) {
            for i in offset..self.gap.lines.len() {
                let line = &self.gap.lines[i];
                if (!tools_only || line.kind == WatchKind::Tool)
                    && (sessions.is_empty()
                        || sessions.iter().any(|id| {
                            self.machine.current(id) == self.machine.current(&line.session)
                        }))
                {
                    self.reply(conn, Response::Watch(line.clone()), false);
                }
            }
            if self.gap.pending.is_empty() {
                self.gap.lines.clear();
            }
        }
        self.watches.insert(conn, token);
    }

    pub(in crate::daemon) fn startup(&mut self) -> Result<(), String> {
        let path = self.cfg.runtime_dir.join("handoff.json");
        let mut handoff: Handoff = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let shims = self
            .host
            .engine
            .hosts()
            .attach_shims()
            .map_err(|e| format!("attaching session shims: {e}"))?;
        if !shims.is_empty() {
            self.host
                .engine
                .hosts()
                .handle(ccm_domain::Command::ClaimHosts {
                    key: crate::daemon::host::WINDOW.into(),
                    sessions: shims.iter().map(|h| h.canonical_id.clone()).collect(),
                });
        }
        let found = self
            .journal
            .startup(&self.cfg, self.clock.epoch_ms(), |pairs| {
                self.host.engine.record_spawn_parents(pairs)
            });
        let effects = self
            .machine
            .recover_hosts(self.clock.now(), found, &shims, handoff.sessions);
        handoff.gap.expires = Some(Instant::now() + crate::client::RETIRE);
        self.gap = handoff.gap;
        self.reduce = handoff.reduce;
        self.restoring = shims
            .into_iter()
            .map(|h| (h.canonical_id.to_string(), h))
            .collect();
        self.execute(effects);
        self.pump(None);
        if !self.restoring.is_empty() {
            return Err("missing shim snapshot during startup".into());
        }
        self.host.engine.publish_status();
        std::fs::remove_file(path).ok();
        Ok(())
    }

    pub(super) fn handoff(&mut self, caller: Option<ConnId>) {
        let mut notify = self.machine.take_subscribers();
        notify.extend(caller);
        self.gap.expires = None;
        for (conn, token) in &self.watches {
            if notify.contains(conn) {
                self.gap.pending.insert(token.clone(), self.gap.lines.len());
            }
        }
        for peer in self.peers.values() {
            peer.disconnect();
        }
        self.peers.clear();
        self.host.engine.detach_for_reload();
        // Drain through Detach before recording the boundary. Events after it belong to the next Hello.
        self.pump(None);
        let handoff = Handoff {
            sessions: self
                .machine
                .sessions()
                .filter(|s| s.warm())
                .map(|s| (s.id.clone(), s.clone()))
                .collect(),
            reduce: std::mem::take(&mut self.reduce),
            gap: std::mem::take(&mut self.gap),
        };
        let path = self.cfg.runtime_dir.join("handoff.json");
        if let Err(e) = serde_json::to_vec(&handoff)
            .map_err(std::io::Error::from)
            .and_then(|bytes| write_via(&tmp_path(&path, std::process::id()), &path, &bytes))
        {
            eprintln!("ccm-orch: saving reload state: {e}");
        }
        self.sync_index();
        // Detached socket writers must flush before the process exits.
        let (tx, rx) = mpsc::channel();
        for (conn, reply) in std::mem::take(&mut self.replies) {
            let response = if notify.contains(&conn) {
                Response::Reloading
            } else {
                Response::error(
                    "the daemon reloaded before confirmation. Check ccm session ls before retrying",
                )
            };
            reply
                .send(Reply {
                    line: line(&response),
                    last: true,
                    flushed: Some(tx.clone()),
                })
                .ok();
        }
        drop(tx);
        let deadline = Instant::now() + Duration::from_millis(250);
        while rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .is_ok()
        {}
    }
}
