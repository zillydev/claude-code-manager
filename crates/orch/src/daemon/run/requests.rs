use std::collections::BTreeMap;

use super::{Daemon, fork};
use crate::daemon::disk;
use crate::journal::{Index, Live};
use crate::machine::{ConnId, Input, listing};
use crate::protocol::{Envelope, Listing, LsSpec, OPENCODE_LINE, Request, Response};
use ccm_domain::{Provider, SessionId};
use claude_code_manager_core::store::paths::id_starts_with;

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
        if protocol_min.max(request.minimum()) > protocol_max.min(crate::protocol::LINE_MAX) {
            return self.reply(conn, Response::error("incompatible CCM protocol"), true);
        }
        let opencode = matches!(
            request,
            Request::Spawn {
                provider: Provider::OpenCode,
                ..
            }
        ) || matches!(&request, Request::Fork { session, .. } if id_starts_with(session, "ses_"))
            || named(&mut request)
                .iter()
                .any(|id| id_starts_with(id, "ses_"));
        match roots {
            Some(roots) if self.cfg.session_roots().refuse(&roots, opencode) => {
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
        self.name_caller(&mut request);
        if let Request::Automation(action) = request {
            if let Some(reply) = self.replies.remove(&conn) {
                self.scheduler.action(
                    action,
                    Box::new(move |response| {
                        reply
                            .send(super::Reply {
                                line: crate::protocol::line(&response),
                                last: true,
                                flushed: None,
                            })
                            .ok();
                    }),
                );
            }
            return;
        }
        if let Request::ReserveWorkspace { workspace, exclude } = request {
            let working = self
                .machine
                .working()
                .map(|s| (s.id.as_str(), s.cwd.as_str()));
            let exclude = exclude.as_deref().map(|id| self.machine.current(id));
            match self
                .host
                .engine
                .hosts()
                .reserve_workspace(&workspace, exclude, working)
            {
                Ok(lease) => {
                    self.reservations.insert(conn, lease);
                    self.reply(conn, Response::Reserved, false);
                }
                Err(why) => self.reply(conn, Response::error(why), true),
            }
            return;
        }
        if matches!(request, Request::Reload) {
            if !self.reservations.is_empty() {
                return self.reply(
                    conn,
                    Response::error("a workspace archive is in progress"),
                    true,
                );
            }
            if !self.forks.is_empty() {
                let why = "a session fork is in progress; reload again in a moment";
                return self.reply(conn, Response::error(why), true);
            }
            if expected_build.is_some_and(|expected| {
                expected != self.cfg.build_id || !crate::config::is_newer_build(&build, &expected)
            }) {
                return self.reply(conn, Response::error("daemon build changed"), true);
            }
            let ready = self
                .leavable()
                .and_then(|()| crate::service::recovery::arm(&self.cfg));
            if let Err(why) = ready {
                return self.reply(conn, Response::error(why), true);
            }
            self.reload = Some(conn);
            return;
        }
        if let Request::Ls(spec) = request {
            let listing = self.listing(spec, protocol_max);
            return self.reply(conn, Response::Listing(listing), true);
        }
        if let Request::Fork {
            session,
            at,
            before,
            name,
            parent,
        } = request
        {
            return self.fork(
                conn,
                fork::Ask {
                    session,
                    at,
                    before,
                    name,
                    parent,
                },
            );
        }
        if let Request::Archive { sessions, archived } = request {
            let response = self
                .archive(sessions, archived)
                .unwrap_or_else(Response::error);
            return self.reply(conn, response, true);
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
        if protocol_max < OPENCODE_LINE
            && let Request::Wait(spec) = &request
            && let Some(id) = spec.sessions.iter().find(|id| self.runs_opencode(id))
        {
            let why = format!(
                "session {id} runs on OpenCode, which this ccm is too old to report on: update ccm"
            );
            return self.reply(conn, Response::error(why), true);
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
        let admission = match (&request, &minted) {
            (
                Request::Spawn {
                    automation: Some(ctx),
                    ..
                },
                Some(id),
            ) => Some(self.scheduler.link(ctx, id)),
            (Request::Send { session, .. }, _) => self
                .machine
                .session(session)
                .and_then(|s| s.automation.as_ref())
                .map(|a| self.scheduler.resume(a)),
            _ => None,
        };
        let _starting = match admission.transpose() {
            Ok(guard) => guard,
            Err(why) => return self.reply(conn, Response::error(format!("{why:#}")), true),
        };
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

    /// The sessions stay as unknown to the machine as they were: nothing here runs one.
    fn archive(&self, sessions: Vec<String>, archived: bool) -> Result<Response, String> {
        let mut ids: Vec<SessionId> = Vec::new();
        for named in sessions {
            let id = match self.machine.session(&named) {
                Some(known) => known.id.clone(),
                None => disk::open(&self.roots, &named)?.session_id,
            };
            let id = SessionId::new(id).map_err(|e| e.to_string())?;
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        self.host.engine.set_archived(&ids, archived)?;
        let sessions = ids.into_iter().map(String::from).collect();
        Ok(Response::Archived { sessions, archived })
    }

    /// Has a request from an OpenCode session's command come from the session the user started, a subagent's too.
    fn name_caller(&self, request: &mut Request) {
        let (from, attempt) = match request {
            Request::Spawn {
                parent, automation, ..
            } => (parent, Some(automation)),
            Request::Fork { parent, .. } => (parent, None),
            Request::ReserveWorkspace { exclude, .. } => (exclude, None),
            _ => return,
        };
        let Some(id) = from else { return };
        *id = disk::caller(&self.roots, id);
        // A subagent's command has none of the variables that name an automation's attempt, nor has the session's own once
        // a terminal opened it. One that no host runs is the terminal's alone, and none of the attempt's work.
        if let Some(attempt) = attempt.filter(|a| a.is_none())
            && let Some(session) = self.machine.session(id)
            && session.provider == Provider::OpenCode
            && session.warm()
        {
            attempt.clone_from(&session.automation);
        }
    }

    /// Reject before the machine journals a turn or marks the session busy.
    fn refusal(&self, request: &Request) -> Option<Response> {
        let cwd = match request {
            Request::Spawn { cwd, .. } => Some(cwd),
            Request::Send { session, .. } => self.machine.session(session).map(|s| &s.cwd),
            _ => None,
        };
        if let Some(cwd) = cwd
            && let Err(why) = self
                .host
                .engine
                .hosts()
                .admit_session(std::path::Path::new(cwd))
        {
            return Some(Response::error(why));
        }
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

    fn runs_opencode(&self, id: &str) -> bool {
        self.machine
            .session(self.machine.current(id))
            .is_some_and(|s| s.provider == Provider::OpenCode)
    }

    /// What `ls` shows a client that speaks `line`: a row it can't read would cost it the whole listing.
    fn listing(&self, spec: LsSpec, line: u32) -> Listing {
        let (shown, unread): (Vec<_>, Vec<_>) = self
            .machine
            .sessions()
            .partition(|s| line >= OPENCODE_LINE || s.provider != Provider::OpenCode);
        let mut list = listing(shown.into_iter(), self.clock.now(), spec);
        list.omitted += unread.iter().filter(|s| !spec.live || s.warm()).count();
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
        if self.index.as_ref() != Some(&index) && self.held.owns_state() {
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
        Request::Close { sessions, .. }
        | Request::Archive { sessions, .. }
        | Request::Watch { sessions, .. } => sessions.iter_mut().collect(),
        Request::Automation(_)
        | Request::ReserveWorkspace { .. }
        | Request::Reload
        | Request::Hello
        | Request::Spawn { .. }
        | Request::Ls(_) => Vec::new(),
        // The thread that makes the copy finds its source, which the daemon need not list.
        Request::Fork { .. } => Vec::new(),
    }
}

/// A fresh session id: a v4 UUID, the form Claude's `--session-id` takes.
fn uuid() -> String {
    ccm_core::hosts::new_prompt_id().0
}
