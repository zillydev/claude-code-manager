//! The verbs: what each client request changes and which host commands, journal entries and replies it makes. A verb
//! that changes a session's state does so before it replies, so `send` then `wait` never races the turn's start.

use super::record::Entry;
use super::session::Session;
use super::wait::Waiter;
use super::{
    Closing, ConnId, Effect, HostCmd, Machine, Millis, PARENT_ENV, SESSION_ENV, Spawning, Watcher,
};
use crate::protocol::{AnswerSpec, Request, Response, State, WaitSpec};

impl Machine {
    pub(super) fn request(
        &mut self,
        conn: ConnId,
        request: Request,
        minted: Option<String>,
        now: Millis,
        out: &mut Vec<Effect>,
    ) {
        match request {
            Request::Hello => self.hello(conn, out),
            Request::Spawn {
                provider,
                cwd,
                prompt,
                model,
                effort,
                parent,
            } => {
                let Some(id) = minted else {
                    return reply(
                        out,
                        conn,
                        Response::error("the daemon minted no id for the spawn"),
                    );
                };
                let mut s = Session::new(id.clone(), provider, cwd.clone(), now);
                (s.model, s.effort, s.parent) = (model.clone(), effort.clone(), parent.clone());
                let mut said = Vec::new();
                s.send(false, now, &mut said);
                self.sessions.insert(id.clone(), s);
                self.spawning.insert(
                    id.clone(),
                    Spawning {
                        conn,
                        deadline: now.saturating_add(self.timers.handshake_ms),
                    },
                );
                let entry = Entry::Spawned {
                    provider,
                    cwd: cwd.clone(),
                    model: model.clone(),
                    effort: effort.clone(),
                    parent: parent.clone(),
                };
                out.push(Effect::Journal {
                    session: id.clone(),
                    entry,
                });
                let env = [(SESSION_ENV.to_owned(), id.clone())]
                    .into_iter()
                    .chain(parent.map(|p| (PARENT_ENV.to_owned(), p)))
                    .collect();
                out.push(Effect::Host(HostCmd::Start {
                    session: id.clone(),
                    provider,
                    cwd,
                    model,
                    effort,
                    env,
                    prompt,
                }));
                self.said(&id, said, now, out);
            }
            Request::Send {
                session,
                prompt,
                now: now_flag,
                model,
                effort,
            } => {
                self.send(conn, &session, prompt, now_flag, model, effort, now, out);
            }
            Request::Wait(spec) => self.wait(conn, spec, now, out),
            Request::Answer {
                session,
                request,
                answer,
            } => self.answer(conn, &session, &request, answer, out),
            Request::Stop { session } => self.stop(conn, &session, now, out),
            Request::Close { sessions, all } => self.close(conn, sessions, all, out),
            Request::Ls => reply(out, conn, Response::error("ls is answered by the daemon")),
            Request::Watch {
                sessions,
                tools_only,
            } => {
                let sessions: Vec<String> = sessions
                    .iter()
                    .map(|s| self.current(s).to_owned())
                    .collect();
                if let Some(missing) = sessions.iter().find(|id| !self.sessions.contains_key(*id)) {
                    return reply(out, conn, unknown(missing));
                }
                out.push(Effect::Reply {
                    conn,
                    response: Response::Watching {
                        sessions: sessions.clone(),
                    },
                    last: false,
                });
                self.watchers.push(Watcher {
                    conn,
                    sessions,
                    tools_only,
                });
            }
        }
    }

    /// A client of another build makes this daemon retire: at once when idle, else once its busy sessions are done.
    fn hello(&mut self, conn: ConnId, out: &mut Vec<Effect>) {
        reply(
            out,
            conn,
            Response::Hello {
                checks_roots: true,
                build: self.build.clone(),
                retiring: self.retiring,
                busy: self.busy(),
            },
        );
    }

    /// Notes that a client of `build` spoke; another build than this daemon's retires it.
    pub(super) fn met(&mut self, build: &str) {
        if build != self.build {
            self.retiring = true;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn send(
        &mut self,
        conn: ConnId,
        session: &str,
        prompt: String,
        now_flag: bool,
        model: Option<String>,
        effort: Option<String>,
        now: Millis,
        out: &mut Vec<Effect>,
    ) {
        let id = self.current(session).to_owned();
        let Some(s) = self.sessions.get_mut(&id) else {
            return reply(out, conn, unknown(session));
        };
        // Held to what the CLI listed; a session whose CLI never listed any (cold since the daemon started) is not.
        if let Some(why) =
            super::lifecycle::unlisted(model.as_deref(), effort.as_deref(), &s.models)
        {
            return reply(out, conn, Response::error(why));
        }
        let cold = !s.warm();
        let mut said = Vec::new();
        let action = s.send(now_flag, now, &mut said);
        let sent = Entry::Sent {
            prompt: cap(&prompt),
            action,
            model: model.clone(),
            effort: effort.clone(),
        };
        if model.is_some() {
            s.model.clone_from(&model);
        }
        if effort.is_some() {
            s.effort.clone_from(&effort);
        }
        let cmd = if cold {
            HostCmd::Resume {
                session: id.clone(),
                provider: s.provider,
                cwd: s.cwd.clone(),
                model: s.model.clone(),
                effort: s.effort.clone(),
                env: [(SESSION_ENV.to_owned(), id.clone())]
                    .into_iter()
                    .chain(s.parent.clone().map(|p| (PARENT_ENV.to_owned(), p)))
                    .collect(),
                prompt: prompt.clone(),
            }
        } else {
            HostCmd::Send {
                session: id.clone(),
                prompt: prompt.clone(),
                mode: action.mode(),
                model,
                effort,
            }
        };
        out.push(Effect::Journal {
            session: id.clone(),
            entry: sent,
        });
        out.push(Effect::Host(cmd));
        self.said(&id, said, now, out);
        reply(
            out,
            conn,
            Response::Sent {
                session: id,
                action,
            },
        );
    }

    /// Waits on sessions the machine knows (the daemon looked any other up on disk first); one it does not is refused.
    fn wait(&mut self, conn: ConnId, mut spec: WaitSpec, now: Millis, out: &mut Vec<Effect>) {
        spec.sessions = spec
            .sessions
            .iter()
            .map(|s| self.current(s).to_owned())
            .collect();
        if let Some(missing) = spec
            .sessions
            .iter()
            .find(|id| !self.sessions.contains_key(*id))
        {
            return reply(out, conn, unknown(missing));
        }
        let deadline = spec.timeout_ms.map(|t| now.saturating_add(t));
        self.waiters.push(Waiter {
            conn,
            spec,
            deadline,
        });
    }

    /// An answer to the card the session is parked on now; one to any other card (stale, or never sent) is refused.
    fn answer(
        &mut self,
        conn: ConnId,
        session: &str,
        request: &str,
        answer: AnswerSpec,
        out: &mut Vec<Effect>,
    ) {
        let id = self.current(session).to_owned();
        let Some(s) = self.sessions.get(&id) else {
            return reply(out, conn, unknown(session));
        };
        let Some(head) = s.cards.first() else {
            return reply(out, conn, stale(&id, request, "it asks nothing now"));
        };
        let Some(card) = s.cards.iter().find(|c| s.request_id(c) == request) else {
            let parked = format!("it is parked on {}", s.request_id(head));
            return reply(out, conn, stale(&id, request, &parked));
        };
        match super::answer::resolve(card, answer) {
            Ok(answer) => {
                out.push(Effect::Journal {
                    session: id.clone(),
                    entry: Entry::Answered {
                        request: request.to_owned(),
                    },
                });
                out.push(Effect::Host(HostCmd::Answer {
                    session: id.clone(),
                    request: card.id.clone(),
                    answer,
                }));
                reply(
                    out,
                    conn,
                    Response::Answered {
                        session: id,
                        request: request.to_owned(),
                    },
                );
            }
            Err(why) => reply(out, conn, Response::error(why)),
        }
    }

    /// Interrupts the turn and keeps the session; ends the host if the turn still runs after the grace. Background work
    /// with no turn is stopped too, and the host may then be reaped.
    fn stop(&mut self, conn: ConnId, session: &str, now: Millis, out: &mut Vec<Effect>) {
        let id = self.current(session).to_owned();
        let grace = self.timers.stop_grace_ms;
        let Some(s) = self.sessions.get_mut(&id) else {
            return reply(out, conn, unknown(session));
        };
        let interrupted = s.state.busy();
        if interrupted {
            out.push(Effect::Host(HostCmd::Stop {
                session: id.clone(),
            }));
        }
        let mut said = Vec::new();
        match s.state {
            State::Running | State::AwaitingInput | State::Starting => {
                s.stop_deadline = Some(now.saturating_add(grace))
            }
            State::BackgroundWork => s.set_background(0, now, &mut said),
            State::Idle | State::Failed | State::Cold => {}
        }
        self.said(&id, said, now, out);
        reply(
            out,
            conn,
            Response::Stopped {
                session: id,
                escalate_after_ms: grace,
                interrupted,
            },
        );
    }

    /// Ends the named hosts (or every one); answers once each has exited and let go of its session's lock.
    fn close(&mut self, conn: ConnId, sessions: Vec<String>, all: bool, out: &mut Vec<Effect>) {
        let ids: Vec<String> = if all {
            self.sessions
                .values()
                .filter(|s| s.warm())
                .map(|s| s.id.clone())
                .collect()
        } else {
            sessions
                .iter()
                .map(|s| self.current(s).to_owned())
                .collect()
        };
        if let Some(missing) = ids.iter().find(|id| !self.sessions.contains_key(*id)) {
            return reply(out, conn, unknown(missing));
        }
        let mut waiting = Vec::new();
        for id in &ids {
            let Some(s) = self.sessions.get_mut(id) else {
                continue;
            };
            if s.warm() {
                s.closing = true;
                out.push(Effect::Host(HostCmd::Close {
                    session: id.clone(),
                }));
                waiting.push(id.clone());
            }
        }
        if waiting.is_empty() {
            reply(out, conn, Response::Closed { sessions: ids });
        } else {
            self.closing.push(Closing {
                conn,
                sessions: ids,
            });
        }
    }
}

pub(super) fn reply(out: &mut Vec<Effect>, conn: ConnId, response: Response) {
    out.push(Effect::Reply {
        conn,
        response,
        last: true,
    });
}

fn unknown(session: &str) -> Response {
    Response::error(format!(
        "no session {session} is known: spawn one, or name a session `ccm sessions list` shows"
    ))
}

fn stale(session: &str, request: &str, why: &str) -> Response {
    Response::error(format!(
        "request {request} is stale for {session}: {why}; `ccm session wait {session}` shows the open one"
    ))
}

/// A prompt as the journal keeps it: its first line, cut.
fn cap(prompt: &str) -> String {
    let first = prompt.lines().next().unwrap_or_default();
    first.chars().take(200).collect()
}
