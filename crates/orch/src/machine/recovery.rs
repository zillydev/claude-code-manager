//! Reconcile live CLI generations before classifying abandoned journal entries as interrupted.

use super::{ConnId, Effect, Entry, Machine, Millis, Outcome, Recovered, Session, stoppable};
use crate::protocol::State;
use ccm_domain::backend::chat::{HostPhase, RunState, TurnOutcome};
use ccm_domain::backend::shim::ShimHello;
use ccm_domain::session::{Provider, SessionState};
use std::collections::BTreeMap;

impl Machine {
    pub(crate) fn take_subscribers(&mut self) -> std::collections::BTreeSet<ConnId> {
        self.waiters
            .drain(..)
            .map(|w| w.conn)
            .chain(self.watchers.drain(..).map(|w| w.conn))
            .collect()
    }

    pub(crate) fn bind_shim(&mut self, id: &str, pid: u32, pgid: Option<i32>, started: i64) {
        if let Some(session) = self.sessions.get_mut(id) {
            session.shim_pid = Some(pid);
            session.pgid = pgid;
            // Card IDs must have the same qualifier on both sides of a daemon restart.
            session.started = started.try_into().unwrap_or_default();
        }
    }

    pub(crate) fn recover_hosts(
        &mut self,
        now: Millis,
        mut found: Vec<Recovered>,
        shims: &[ShimHello],
        mut saved: BTreeMap<String, Session>,
    ) -> Vec<Effect> {
        let mut out = Vec::new();
        for hello in shims {
            let id = hello.canonical_id.as_str();
            let launch = hello.launch_id.as_str();
            let previous = found
                .iter()
                .position(|r| r.session == id || r.session == launch)
                .map(|at| found.swap_remove(at));
            let mut s = saved
                .remove(id)
                .or_else(|| saved.remove(launch))
                .filter(|s| s.shim_pid == Some(hello.pid))
                .unwrap_or_else(|| Session::new(id.into(), hello.provider, hello.cwd.clone(), now));
            if let Some(r) = previous {
                if r.session != id {
                    out.push(Effect::JournalRekey {
                        from: r.session,
                        to: id.into(),
                    });
                }
                for alias in r.aliases {
                    self.forwards.insert(alias, id.into());
                }
                if s.shim_pid.is_none() {
                    s.state = r.last;
                    s.since = r.at_ms;
                    s.automation = r.automation;
                    s.parent = r.parent;
                }
            } else {
                out.push(Effect::Journal {
                    session: id.into(),
                    entry: match &hello.automation {
                        Some(ctx) => Entry::Spawned {
                            provider: hello.provider,
                            cwd: hello.cwd.clone(),
                            model: hello.wants.model.clone(),
                            effort: hello.wants.effort.clone(),
                            parent: hello.parent.clone(),
                            automation: Some(ctx.clone()),
                        },
                        None => Entry::Known {
                            provider: hello.provider,
                            cwd: hello.cwd.clone(),
                        },
                    },
                });
            }
            if launch != id {
                self.forwards.insert(launch.into(), id.into());
            }
            if s.state == State::Cold {
                s.state = State::Starting;
            }
            s.id = id.into();
            s.automation = s.automation.or_else(|| hello.automation.clone());
            s.parent = s.parent.or_else(|| hello.parent.clone());
            self.sessions.insert(id.into(), s);
            self.bind_shim(id, hello.pid, hello.pgid, hello.started_ms);
        }
        self.recover(found, &mut out);
        self.settle(now, &mut out);
        out
    }

    /// The snapshot covers the buffered history, including any events lost to ring overflow.
    pub(crate) fn reconcile(&mut self, hello: &ShimHello, now: Millis) -> Vec<Effect> {
        let id = hello.canonical_id.as_str();
        let Some(s) = self.sessions.get_mut(id) else {
            return vec![];
        };
        let snap = &hello.snapshot;
        let ran = (s.model.clone(), s.effort.clone());
        s.models = snap
            .info
            .as_ref()
            .map(|i| i.models.clone())
            .unwrap_or_default();
        let opencode = s.provider == Provider::OpenCode;
        // One that starts wants what it may yet be refused.
        if !opencode || hello.phase != HostPhase::Starting {
            s.model = hello
                .wants
                .model
                .clone()
                .or_else(|| snap.settings.model.clone());
            s.effort = hello
                .wants
                .effort
                .clone()
                .or_else(|| snap.settings.effort.clone());
        }
        let mut out = Vec::new();
        if opencode && ran != (s.model.clone(), s.effort.clone()) {
            out.push(Effect::Journal {
                session: id.to_owned(),
                entry: Entry::settings(s),
            });
        }
        s.background = snap.activity.background;
        s.tasks = stoppable(&snap.activity.background_tasks);
        s.waiting = hello.waiting;
        // The host lists a card until its answer settles.
        (s.answered, s.cards) = snap
            .requests
            .iter()
            .cloned()
            .partition(|card| hello.answering.as_ref() == Some(&card.id));
        s.step.clone_from(&snap.activity.label);
        s.closing = hello.phase == HostPhase::Closing;
        s.last_wire = u64::try_from(hello.last_wire_ms).unwrap_or(now).min(now);
        let ended = snap.activity.ended.map(|end| end.outcome);
        let active = hello.turn_active.unwrap_or(
            snap.run != RunState::Idle
                || (hello.state.is_busy() && ended.is_none() && s.background == 0),
        );
        let failure = snap.failure.as_ref().map(|f| f.message.clone());
        s.failure = if active { failure.clone() } else { None };
        s.interrupted = !active && ended == Some(TurnOutcome::Stopped);
        s.outcome = if active {
            Outcome::None
        } else if ended == Some(TurnOutcome::Failed) || (ended.is_none() && failure.is_some()) {
            Outcome::Failed(failure.unwrap_or_else(|| "the turn failed".into()))
        } else {
            Outcome::Done
        };
        let answered = s.cards.is_empty() && hello.answering.is_some();
        let state = if hello.state == SessionState::AwaitingInput && !answered {
            State::AwaitingInput
        } else if hello.phase == HostPhase::Starting && s.state == State::Starting {
            State::Starting
        } else {
            s.turn_state()
        };
        let mut said = Vec::new();
        s.set(state, now, &mut said);
        self.said(id, said, &mut out);
        self.settle(now, &mut out);
        out
    }
}
