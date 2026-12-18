use std::collections::BTreeMap;

use super::Daemon;
use crate::daemon::disk;
use crate::journal::{Index, Live};
use crate::machine::{ConnId, Input, listing};
use crate::protocol::{Envelope, Listing, LsSpec, Request, Response};

impl Daemon {
    /// A request, with every session it names that the machine does not know found on disk first.
    pub(super) fn request(&mut self, conn: ConnId, envelope: Envelope) {
        let Envelope {
            build,
            watch_id,
            expected_build,
            protocol_min,
            protocol_max,
            roots,
            mut request,
        } = envelope;
        if protocol_min.max(crate::protocol::LINE_MIN) > protocol_max.min(crate::protocol::LINE_MAX)
        {
            return self.reply(conn, Response::error("incompatible CCM protocol"), true);
        }
        match roots {
            Some(roots) if *roots != self.cfg.session_roots() => {
                return self.reply(conn, Response::error(
                    "the running daemon uses different session roots. Set CCM_ORCH_RUNTIME_DIR to a separate directory for this environment"
                ), true);
            }
            None if !matches!(request, Request::Hello) => {
                return self.reply(conn, Response::error(
                    "this client did not send its session roots. Update ccm or set CCM_ORCH_RUNTIME_DIR to a separate directory"
                ), true);
            }
            _ => {}
        }
        if matches!(request, Request::Reload) {
            if expected_build.is_some_and(|expected| {
                expected != self.cfg.build_id || !crate::config::is_newer_build(&build, &expected)
            }) {
                return self.reply(conn, Response::error("daemon build changed"), true);
            }
            if self
                .machine
                .sessions()
                .any(|s| s.warm() && s.shim_pid.is_none())
            {
                return self.reply(
                    conn,
                    Response::error("this daemon has in-process sessions"),
                    true,
                );
            }
            if !self.host.engine.hosts().activity().is_empty()
                && let Err(why) = crate::service::check_reload(&self.cfg, Some(std::process::id()))
            {
                return self.reply(conn, Response::error(why), true);
            }
            self.reload = Some(conn);
            return;
        }
        if let Request::Ls(spec) = request {
            let listing = self.listing(spec);
            return self.reply(conn, Response::Listing(listing), true);
        }
        for id in named(&mut request) {
            if self.machine.session(id).is_some() {
                continue;
            }
            // The machine matches ids exactly, so the reader is where a prefix resolves: its refusal (no such session,
            // or a prefix several sessions share) is the caller's answer.
            match disk::find(&self.roots, id) {
                Ok(found) => {
                    id.clone_from(&found.session);
                    if self.machine.session(id).is_none() {
                        self.step(Input::Known {
                            session: found.session,
                            provider: found.provider,
                            cwd: found.cwd,
                        });
                    }
                }
                Err(why) => return self.reply(conn, Response::error(why), true),
            }
        }
        if let Some(refusal) = self.refusal(&request) {
            return self.reply(conn, refusal, true);
        }
        let watch = match &request {
            Request::Watch {
                sessions,
                tools_only,
            } => watch_id.map(|id| (id, sessions.clone(), *tools_only)),
            _ => None,
        };
        let minted = matches!(request, Request::Spawn { .. }).then(uuid);
        self.step(Input::Request {
            conn,
            request,
            minted,
        });
        if let Some((token, sessions, tools_only)) = watch
            && self.replies.contains_key(&conn)
        {
            self.subscribe(conn, token, &sessions, tools_only);
        }
    }

    /// What must be refused before the machine sees it: a spawn in a folder that is not there, and a send that would
    /// resume a session another process (the app) hosts now.
    fn refusal(&self, request: &Request) -> Option<Response> {
        if let Request::Send { session, .. } = request
            && let Ok(id) = ccm_domain::SessionId::new(self.machine.current(session))
            && self.host.engine.hosts().deleting(&id)
        {
            return Some(Response::error(ccm_core::hosts::DELETING));
        }
        match request {
            Request::Spawn { cwd, .. } if !std::path::Path::new(cwd).is_dir() => {
                Some(Response::error(format!("{cwd} is not a folder")))
            }
            Request::Send { session, .. }
                if self.machine.session(session).is_some_and(|s| !s.warm()) =>
            {
                // A cold session's lock is never this daemon's: whoever holds it runs a CLI on it now.
                let held =
                    crate::lock::sessions(&self.cfg).holder(self.machine.current(session))?;
                Some(Response::error(format!(
                    "session {session} is live in {} (pid {}); close it there first",
                    held.owner, held.pid
                )))
            }
            _ => None,
        }
    }

    fn listing(&self, spec: LsSpec) -> Listing {
        let mut list = listing(self.machine.sessions(), self.clock.now(), spec);
        // Worker memory includes warm hosts beyond the displayed page.
        let rss: BTreeMap<_, _> = self
            .machine
            .sessions()
            .filter(|s| s.warm())
            .map(|s| {
                (
                    s.id.as_str(),
                    self.host
                        .pgid(&s.id)
                        .and_then(ccm_core::process::group_footprint),
                )
            })
            .collect();
        list.worker_bytes = rss.values().flatten().sum();
        for row in &mut list.sessions {
            if let Some(bytes) = rss.get(row.session.as_str()) {
                row.rss_bytes = *bytes;
                row.branch = ccm_core::store::branch_of(std::path::Path::new(&row.cwd));
            }
        }
        list.free_disk_bytes = disk::free_bytes(&self.cfg.state_dir);
        list
    }

    /// Rewrites the live-hosting index when the warm sessions changed.
    pub(super) fn sync_index(&mut self) {
        let unbound: Vec<_> = self
            .machine
            .sessions()
            .filter(|s| s.warm() && s.shim_pid.is_none())
            .filter_map(|s| {
                let id = ccm_domain::SessionId::new(&s.id).ok()?;
                let (pid, started) = self.host.engine.hosts().shim_identity(&id)?;
                Some((s.id.clone(), pid, started))
            })
            .collect();
        for (id, pid, started) in unbound {
            self.machine
                .bind_shim(&id, pid, self.host.pgid(&id), started);
        }
        let sessions = self
            .machine
            .sessions()
            .filter(|s| s.warm())
            .map(|s| Live {
                session: s.id.clone(),
                provider: s.provider,
                state: s.state,
                pgid: s.pgid.or_else(|| self.host.pgid(&s.id)),
            })
            .collect();
        let index = Index {
            pid: std::process::id(),
            sessions,
        };
        if self.index.as_ref() != Some(&index) {
            if let Err(err) = self.journal.write_index(&index) {
                eprintln!("ccm-orch: writing the live index: {err}");
            }
            self.index = Some(index);
        }
    }
}

/// The session ids a request names, to resolve in place.
fn named(request: &mut Request) -> Vec<&mut String> {
    match request {
        Request::Send { session, .. }
        | Request::Answer { session, .. }
        | Request::Stop { session } => vec![session],
        Request::Wait(spec) => spec.sessions.iter_mut().collect(),
        Request::Close { sessions, .. } | Request::Watch { sessions, .. } => {
            sessions.iter_mut().collect()
        }
        Request::Reload | Request::Hello | Request::Spawn { .. } | Request::Ls(_) => Vec::new(),
    }
}

/// A fresh session id: a v4 UUID, the form Claude's `--session-id` takes.
fn uuid() -> String {
    ccm_core::hosts::new_prompt_id().0
}
