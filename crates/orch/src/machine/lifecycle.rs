//! A host's life around the verbs: the spawn handshake (where a model or effort the CLI does not list is refused), a
//! start that failed, and every deadline (a handshake that never came, a stop the CLI ignored, an idle host's TTL, the
//! daemon's own idle exit and a retiring daemon's exit), plus the sessions a restarted daemon finds in its journal.

use ccm_domain::backend::chat::{ModelChoice, split_unlisted};

use super::record::{Entry, Recovered};
use super::session::{Outcome, Session};
use super::verbs::reply;
use super::{Effect, HostCmd, Machine, Millis};
use crate::protocol::{Response, State};

impl Machine {
    /// The CLI's first `Info`: a spawn waiting on it answers with the session's id, or, when the CLI lists models and
    /// names none the spawn asked for, is refused and its host ended.
    pub(super) fn handshake(&mut self, id: &str, models: &[ModelChoice], out: &mut Vec<Effect>) {
        let Some(spawn) = self.spawning.remove(id) else {
            return;
        };
        let Some(s) = self.sessions.get_mut(id) else {
            return;
        };
        if let Some(why) = unlisted(s.model.as_deref(), s.effort.as_deref(), models) {
            out.push(Effect::Journal {
                session: id.to_owned(),
                entry: Entry::Refused { why: why.clone() },
            });
            out.push(Effect::Host(HostCmd::Close {
                session: id.to_owned(),
            }));
            // The caller never got the id: the session leaves no row behind.
            self.sessions.remove(id);
            return reply(out, spawn.conn, Response::error(why));
        }
        let response = Response::Spawned {
            session: id.to_owned(),
            provider: s.provider,
            model: s.model.clone(),
            effort: s.effort.clone(),
        };
        reply(out, spawn.conn, response);
    }

    /// The CLI exited before its handshake: the spawn waiting on it is refused with why.
    pub(super) fn spawn_failed(&mut self, id: &str, out: &mut Vec<Effect>) {
        let Some(spawn) = self.spawning.remove(id) else {
            return;
        };
        let why = match self.sessions.get(id).map(|s| &s.outcome) {
            Some(Outcome::HostDied(why) | Outcome::Failed(why)) => why.clone(),
            _ => "the CLI exited before it was ready".to_owned(),
        };
        out.push(Effect::Journal {
            session: id.to_owned(),
            entry: Entry::Refused { why: why.clone() },
        });
        self.sessions.remove(id);
        reply(out, spawn.conn, Response::error(why));
    }

    pub(super) fn tick(&mut self, now: Millis, out: &mut Vec<Effect>) {
        let late: Vec<String> = self
            .spawning
            .iter()
            .filter(|(_, s)| s.deadline <= now)
            .map(|(id, _)| id.clone())
            .collect();
        for id in late {
            if let Some(spawn) = self.spawning.remove(&id) {
                let why = format!(
                    "the CLI did not finish starting within {} s",
                    self.timers.handshake_ms / 1000
                );
                reply(out, spawn.conn, Response::error(why));
                self.end(
                    &id,
                    Entry::Refused {
                        why: "no handshake".into(),
                    },
                    out,
                );
                self.sessions.remove(&id);
            }
        }
        let ignored: Vec<String> = self
            .sessions
            .values()
            .filter(|s| s.stop_deadline.is_some_and(|d| d <= now) && s.state.busy())
            .map(|s| s.id.clone())
            .collect();
        for id in ignored {
            self.end(&id, Entry::Escalated, out);
        }
        let ttl = self.timers.idle_ttl_ms;
        let idle: Vec<String> = self
            .sessions
            .values()
            .filter(|s| s.reap_at(ttl).is_some_and(|at| at <= now))
            .map(|s| s.id.clone())
            .collect();
        for id in idle {
            self.end(&id, Entry::Reaped, out);
        }
        if self.retiring && !self.busy() {
            let warm: Vec<String> = self
                .sessions
                .values()
                .filter(|s| s.warm() && !s.closing)
                .map(|s| s.id.clone())
                .collect();
            for id in warm {
                self.end(&id, Entry::Retired, out);
            }
        }
        let warm = self.sessions.values().any(Session::warm) || !self.spawning.is_empty();
        let idle_out = self
            .empty_since
            .is_some_and(|since| since.saturating_add(self.timers.daemon_idle_ms) <= now);
        if !warm && !self.exited && (idle_out || self.retiring) {
            self.exited = true;
            out.push(Effect::Exit);
        }
    }

    /// Ends `id`'s host, noting why; its `Exit` fact makes it cold.
    fn end(&mut self, id: &str, why: Entry, out: &mut Vec<Effect>) {
        let Some(s) = self.sessions.get_mut(id) else {
            return;
        };
        s.closing = true;
        s.stop_deadline = None;
        out.push(Effect::Journal {
            session: id.to_owned(),
            entry: why,
        });
        out.push(Effect::Host(HostCmd::Close {
            session: id.to_owned(),
        }));
    }

    /// When the machine next needs a `Tick` with nothing else happening; `None` waits for input alone.
    pub fn next_deadline(&self) -> Option<Millis> {
        if self.exited {
            return None;
        }
        let quiet = self.timers.quiet_ms;
        let waits = self
            .waiters
            .iter()
            .filter_map(|w| w.next_deadline(&self.sessions, &self.forwards, quiet));
        let spawns = self.spawning.values().map(|s| s.deadline);
        let stops = self.sessions.values().filter_map(|s| s.stop_deadline);
        let reaps = self
            .sessions
            .values()
            .filter_map(|s| s.reap_at(self.timers.idle_ttl_ms));
        let warm = self.sessions.values().any(Session::warm) || !self.spawning.is_empty();
        let exit = self.empty_since.filter(|_| !warm).map(|since| {
            if self.retiring {
                since
            } else {
                since.saturating_add(self.timers.daemon_idle_ms)
            }
        });
        let retire = (self.retiring && !self.busy() && warm).then_some(0);
        waits
            .chain(spawns)
            .chain(stops)
            .chain(reaps)
            .chain(exit)
            .chain(retire)
            .min()
    }

    /// The sessions a previous daemon journaled: cold now, and a turn it left running reads as its host having died,
    /// never replayed.
    pub(super) fn recover(&mut self, found: Vec<Recovered>, now: Millis, out: &mut Vec<Effect>) {
        for r in found {
            let mut s = Session::new(r.session.clone(), r.provider, r.cwd, now);
            (s.model, s.effort, s.parent, s.reply) = (r.model, r.effort, r.parent, r.reply);
            s.outcome = if r.last.busy() {
                out.push(Effect::Journal {
                    session: r.session.clone(),
                    entry: Entry::Interrupted,
                });
                Outcome::HostDied(super::record::INTERRUPTED.into())
            } else if let Some(why) = r.failure {
                Outcome::Failed(why)
            } else if r.last == State::Failed {
                Outcome::Failed("the turn failed".into())
            } else {
                Outcome::Done
            };
            self.sessions.entry(r.session).or_insert(s);
        }
    }
}

/// Why `model` or `effort` is not one `models` lists, when the CLI listed any.
pub(super) fn unlisted(
    model: Option<&str>,
    effort: Option<&str>,
    models: &[ModelChoice],
) -> Option<String> {
    if models.is_empty() {
        return None;
    }
    let ids = || {
        models
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (choice, level) = match model {
        Some(model) => {
            let (base, level) = split_unlisted(models, model);
            let found = models
                .iter()
                .find(|m| m.id == base || m.resolved.as_deref() == Some(base));
            let Some(found) = found else {
                return Some(format!(
                    "model {model} is not one this CLI lists: {}",
                    ids()
                ));
            };
            (Some(found), level)
        }
        None => (None, None),
    };
    let effort = effort.or(level)?;
    let efforts: Vec<&str> = match choice {
        Some(m) => m.efforts.iter().map(String::as_str).collect(),
        None => models
            .iter()
            .flat_map(|m| m.efforts.iter().map(String::as_str))
            .collect(),
    };
    (!efforts.contains(&effort)).then(|| {
        let of = choice.map_or_else(|| "any model".to_owned(), |m| m.id.clone());
        format!(
            "effort {effort} is not one {of} takes: {}",
            if efforts.is_empty() {
                "none".to_owned()
            } else {
                efforts.join(", ")
            }
        )
    })
}
