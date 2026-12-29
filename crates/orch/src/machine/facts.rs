//! What a host reports: each fact moves its session (`Session::apply`), may answer a spawn waiting on the handshake or
//! a close waiting on the exit, is journaled and shown to every `watch` following the session, and a CLI that named
//! the session anew (Agy, Codex, OpenCode) moves it, its waiters and its journal to that id.

use super::record::Entry;
use super::{Effect, Fact, HostCmd, Machine, Millis, Outcome};
use crate::protocol::{Response, WatchKind};

impl Machine {
    pub(super) fn fact(&mut self, session: &str, fact: Fact, now: Millis, out: &mut Vec<Effect>) {
        let mut id = self.current(session).to_owned();
        if let Fact::Info {
            native: Some(native),
            ..
        } = &fact
            && *native != id
        {
            self.rekey(&id, native, out);
            id = self.current(session).to_owned();
        }
        let exit = matches!(fact, Fact::Exit { .. });
        let Some(s) = self.sessions.get_mut(&id) else {
            if exit && self.ending.remove(&id) {
                self.settle_closes(out);
            }
            return;
        };
        let mut said = Vec::new();
        let info = matches!(fact, Fact::Info { .. });
        let models = if let Fact::Info { models, .. } = &fact {
            models.clone()
        } else {
            Vec::new()
        };
        if !models.is_empty() {
            s.models.clone_from(&models);
        }
        let before = s.outcome.clone();
        let settings = matches!(fact, Fact::Settings { .. }) && s.says_settings();
        if fact == Fact::Running && s.woken_by_stop() {
            out.push(Effect::Host(HostCmd::Stop {
                session: id.clone(),
            }));
        }
        let interrupted = matches!(
            fact,
            Fact::TurnEnded {
                interrupted: true,
                ..
            }
        );
        s.apply(fact, now, &mut said);
        if settings {
            out.push(Effect::Journal {
                session: id.clone(),
                entry: Entry::settings(s),
            });
        }
        if interrupted {
            out.push(Effect::Journal {
                session: id.clone(),
                entry: Entry::TurnInterrupted,
            });
        }
        // A detached card can hide both the start and the end of a turn from state records.
        let change = match (&before, &s.outcome) {
            (old, new) if old == new => None,
            (_, Outcome::Failed(why) | Outcome::HostDied(why)) => {
                Some(Entry::Failed { why: why.clone() })
            }
            (Outcome::Failed(_) | Outcome::HostDied(_), _) => Some(Entry::FailureCleared),
            _ => None,
        };
        if let Some(entry) = change {
            out.push(Effect::Journal {
                session: id.clone(),
                entry,
            });
        }
        // `Session::warm`: a crash leaves the session `Failed`, a state hosts run in, with no CLI left.
        let warm = s.warm();
        if info {
            self.handshake(&id, &models, out);
        }
        if exit {
            self.spawn_failed(&id, out);
        }
        self.said(&id, said, out);
        if !warm && exit {
            self.settle_closes(out);
        }
    }

    /// Answers every close whose sessions all have no host left.
    fn settle_closes(&mut self, out: &mut Vec<Effect>) {
        let closes = std::mem::take(&mut self.closing);
        for mut close in closes {
            if close
                .sessions
                .iter()
                .all(|c| !self.ending.contains(c) && self.sessions.get(c).is_none_or(|s| !s.warm()))
            {
                let response = Response::Closed {
                    sessions: std::mem::take(&mut close.sessions),
                };
                out.push(Effect::Reply {
                    conn: close.conn,
                    response,
                    last: true,
                });
            } else {
                self.closing.push(close);
            }
        }
    }

    /// Hands what a session said to its journal and to every `watch` following it.
    pub(super) fn said(
        &mut self,
        session: &str,
        said: Vec<(WatchKind, String)>,
        out: &mut Vec<Effect>,
    ) {
        for (kind, text) in said {
            out.push(Effect::Journal {
                session: session.to_owned(),
                entry: Entry::said(kind, &text),
            });
            for w in self
                .watchers
                .iter()
                .filter(|w| (!w.tools_only || kind == WatchKind::Tool) && follows(w, session))
            {
                out.push(Effect::Watch {
                    conn: w.conn,
                    session: session.to_owned(),
                    kind,
                    text: text.clone(),
                });
            }
        }
    }

    /// The session goes by `to` from now on: its state, waiters, a spawn waiting on it and its journal move there.
    pub(super) fn rekey(&mut self, from: &str, to: &str, out: &mut Vec<Effect>) {
        let from = self.current(from).to_owned();
        if from == to || self.sessions.contains_key(to) || self.forwards.contains_key(to) {
            return;
        }
        let Some(mut s) = self.sessions.remove(&from) else {
            return;
        };
        s.id = to.to_owned();
        self.sessions.insert(to.to_owned(), s);
        self.forwards.insert(from.clone(), to.to_owned());
        for session in self.sessions.values_mut() {
            if session.parent.as_deref() == Some(&from) {
                session.parent = Some(to.to_owned());
            }
        }
        if let Some(spawn) = self.spawning.remove(&from) {
            self.spawning.insert(to.to_owned(), spawn);
        }
        for list in self
            .waiters
            .iter_mut()
            .map(|w| &mut w.spec.sessions)
            .chain(self.watchers.iter_mut().map(|w| &mut w.sessions))
        {
            list.iter_mut()
                .filter(|id| **id == from)
                .for_each(|id| *id = to.to_owned());
        }
        for close in &mut self.closing {
            close
                .sessions
                .iter_mut()
                .filter(|id| **id == from)
                .for_each(|id| *id = to.to_owned());
        }
        out.push(Effect::JournalRekey {
            from,
            to: to.to_owned(),
        });
    }
}

fn follows(w: &super::Watcher, session: &str) -> bool {
    w.sessions.is_empty() || w.sessions.iter().any(|s| s == session)
}
