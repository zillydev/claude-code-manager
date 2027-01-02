//! The verbs: what each client request changes and which host commands, journal entries and replies it makes. A verb
//! that changes a session's state does so before it replies, so `send` then `wait` never races the turn's start.

use super::record::Entry;
use super::session::Session;
use super::wait::Waiter;
use super::{
    Closing, ConnId, Effect, Forked, HostCmd, Machine, Millis, Spawning, Watcher, session_env,
};
use crate::protocol::{AnswerSpec, Request, Response, State, WaitSpec};
use ccm_domain::{
    Provider,
    backend::chat::{ChatCommand, SendMode, unlisted},
};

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
            Request::Automation(_)
            | Request::Reload
            | Request::ReserveWorkspace { .. }
            | Request::Archive { .. }
            | Request::Fork { .. } => reply(
                out,
                conn,
                Response::error("this request is handled by the daemon"),
            ),
            Request::Hello => self.hello(conn, out),
            Request::Spawn {
                automation,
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
                let parent = parent.map(|p| self.current(&p).to_owned());
                let mut s = Session::new(id.clone(), provider, cwd.clone(), now);
                s.automation = automation.clone();
                (s.model, s.effort, s.parent) = (model.clone(), effort.clone(), parent.clone());
                let mut said = Vec::new();
                s.send(SendMode::Queue, now, &mut said);
                self.sessions.insert(id.clone(), s);
                self.spawning.insert(
                    id.clone(),
                    Spawning {
                        conn,
                        deadline: now.saturating_add(self.timers.handshake_ms),
                    },
                );
                let entry = Entry::Spawned {
                    automation: automation.clone(),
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
                let env = session_env(&id, parent.as_deref(), automation.as_ref());
                out.push(Effect::Host(HostCmd::Start {
                    session: id.clone(),
                    provider,
                    cwd,
                    model,
                    effort,
                    env,
                    prompt,
                }));
                self.said(&id, said, out);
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
            } => self.answer(conn, &session, &request, answer, now, out),
            Request::Stop { session } => self.stop(conn, &session, true, now, out),
            Request::Close { sessions, all } => self.close(conn, sessions, all, out),
            Request::Ls(_) => reply(out, conn, Response::error("ls is answered by the daemon")),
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

    fn hello(&mut self, conn: ConnId, out: &mut Vec<Effect>) {
        reply(
            out,
            conn,
            Response::Hello {
                checks_roots: true,
                build: self.build.clone(),
                retiring: false,
                duplex: true,
                protocol: ccm_domain::backend::wire::PROTOCOL,
                line: crate::protocol::LINE_MAX,
                busy: self.busy(),
            },
        );
    }

    pub(super) fn ui(
        &mut self,
        chat: super::UiChat,
        picks: Option<ccm_domain::backend::chat::Applied>,
        now: Millis,
        out: &mut Vec<Effect>,
    ) {
        let id = self.current(chat.session.as_str()).to_owned();
        if let Some(s) = self.sessions.get_mut(&id) {
            let takes = s.takes_settings();
            if let Some(picks) = picks.filter(|_| takes) {
                s.model = picks.model;
                s.effort = picks.effort;
            }
            match &chat.command {
                ChatCommand::Send { text, mode, .. } => {
                    let mut said = vec![];
                    let action = s.send(*mode, now, &mut said);
                    s.seeded = false;
                    out.push(Effect::Journal {
                        session: id.clone(),
                        entry: Entry::Sent {
                            prompt: cap(text),
                            action,
                            model: s.model.clone(),
                            effort: s.effort.clone(),
                        },
                    });
                    self.said(&id, said, out);
                }
                ChatCommand::Answer { request, .. } => {
                    if let Some(card) = s.cards.iter().find(|card| card.id == *request) {
                        out.push(Effect::Journal {
                            session: id.clone(),
                            entry: Entry::Answered {
                                request: s.request_id(card),
                            },
                        });
                        let mut said = Vec::new();
                        s.answer(request, now, &mut said);
                        self.said(&id, said, out);
                    }
                }
                ChatCommand::Stop => {
                    // The app stops each task by itself: this one meant a turn that has just ended.
                    self.stop(chat.conn, &id, false, now, out);
                    return;
                }
                ChatCommand::SetModel { model } if takes => s.model.clone_from(model),
                ChatCommand::SetEffort { effort } if takes => s.effort.clone_from(effort),
                ChatCommand::Close { force } if *force || !s.holds_card() => s.closing = s.warm(),
                _ => {}
            }
        }
        out.push(Effect::Ui(Box::new(chat)));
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
        // OpenCode keeps a session's settings itself, and a terminal may change them while no host hears of it.
        let (cold, own) = (!s.warm(), s.provider == Provider::OpenCode);
        let on = s
            .model
            .as_deref()
            .filter(|_| own && !cold && effort.is_some());
        let on = model.as_deref().or(on);
        // OpenCode takes any model and then runs the prompt on the one before, so an unchecked one is not passed on.
        let named = model.is_some() || effort.is_some();
        if own && named && s.state == State::Starting && s.models.is_empty() {
            let why = format!(
                "session {id} is still starting, and the models it can run on are not known yet: send again in a moment"
            );
            return reply(out, conn, Response::error(why));
        }
        // Held to what the CLI listed; a session whose CLI never listed any (cold since the daemon started) is not.
        if let Some(why) = unlisted(s.provider, on, effort.as_deref(), &s.models) {
            return reply(out, conn, Response::error(why));
        }
        let takes = s.takes_settings();
        let mut said = Vec::new();
        let mode = match (s.provider, now_flag) {
            (Provider::Agy, _) | (Provider::Codex | Provider::OpenCode, true) => SendMode::Steer,
            (Provider::Claude, true) => SendMode::Interrupt,
            (_, false) => SendMode::Queue,
        };
        let action = s.send(mode, now, &mut said);
        let seeded = std::mem::take(&mut s.seeded);
        let sent = Entry::Sent {
            prompt: cap(&prompt),
            action,
            model: model.clone(),
            effort: effort.clone(),
        };
        if takes && model.is_some() {
            s.model.clone_from(&model);
        }
        // A fork's inherited level belongs to its inherited model.
        if takes && (effort.is_some() || seeded && model.is_some()) {
            s.effort.clone_from(&effort);
        }
        let cmd = if cold {
            let (model, effort) = if own && (!seeded || model.is_some()) {
                (model, effort)
            } else if own {
                (s.model.clone(), effort.or_else(|| s.effort.clone()))
            } else {
                (s.model.clone(), s.effort.clone())
            };
            HostCmd::Resume {
                session: id.clone(),
                provider: s.provider,
                cwd: s.cwd.clone(),
                model,
                effort,
                env: session_env(&id, s.parent.as_deref(), s.automation.as_ref()),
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
        self.said(&id, said, out);
        reply(
            out,
            conn,
            Response::Sent {
                session: id,
                action,
            },
        );
    }

    /// Records a fork before its caller hears its id, so a `send` or `ls` right after finds it.
    pub(super) fn forked(
        &mut self,
        conn: ConnId,
        fork: Forked,
        now: Millis,
        out: &mut Vec<Effect>,
    ) {
        let Forked {
            session,
            from,
            provider,
            cwd,
            model,
            effort,
            parent,
            turn,
            turn_id,
            repairs,
        } = fork;
        let parent = parent.map(|p| self.current(&p).to_owned());
        let s = self
            .sessions
            .entry(session.clone())
            .or_insert_with(|| Session::new(session.clone(), provider, cwd, now));
        s.parent = parent;
        // The app can list the copy and send to it before this hears of it.
        if !s.warm() {
            (s.model, s.effort, s.seeded) = (model, effort, true);
        }
        out.push(Effect::Journal {
            session: session.clone(),
            entry: Entry::Forked {
                from: from.clone(),
                provider,
                cwd: s.cwd.clone(),
                model: s.model.clone(),
                effort: s.effort.clone(),
                parent: s.parent.clone(),
                seeded: s.seeded,
            },
        });
        reply(
            out,
            conn,
            Response::Forked {
                session,
                from,
                provider,
                turn,
                turn_id,
                repairs,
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
        now: Millis,
        out: &mut Vec<Effect>,
    ) {
        let id = self.current(session).to_owned();
        let Some(s) = self.sessions.get_mut(&id) else {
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
                let card = card.id.clone();
                let mut said = Vec::new();
                s.answer(&card, now, &mut said);
                self.said(&id, said, out);
                out.push(Effect::Host(HostCmd::Answer {
                    session: id.clone(),
                    request: card,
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

    /// Interrupts the turn, or between turns, if `work` is meant too, ends what ran on past the last; the session stays.
    /// Its host is ended if that still runs after the grace.
    fn stop(
        &mut self,
        conn: ConnId,
        session: &str,
        work: bool,
        now: Millis,
        out: &mut Vec<Effect>,
    ) {
        let id = self.current(session).to_owned();
        let grace = self.timers.stop_grace_ms;
        let Some(s) = self.sessions.get_mut(&id) else {
            return reply(out, conn, unknown(session));
        };
        let interrupted = s.state.busy();
        let deadline = now.saturating_add(grace);
        let work = if work && interrupted {
            s.stop_work(deadline)
        } else {
            Vec::new()
        };
        let mut said = Vec::new();
        if work.is_empty() {
            if interrupted {
                out.push(Effect::Host(HostCmd::Stop {
                    session: id.clone(),
                }));
            }
            match s.state {
                State::Running | State::AwaitingInput | State::Starting => {
                    s.stop_deadline = Some(deadline)
                }
                // Agy cancels all its work at once, and may leave it counted.
                State::BackgroundWork if s.tasks.is_empty() => s.set_background(0, now, &mut said),
                State::BackgroundWork | State::Idle | State::Failed | State::Cold => {}
            }
        }
        out.extend(work.into_iter().map(|task| {
            Effect::Host(HostCmd::StopTask {
                session: id.clone(),
                task,
            })
        }));
        self.said(&id, said, out);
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
