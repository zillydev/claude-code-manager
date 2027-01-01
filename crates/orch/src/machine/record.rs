//! What the journal keeps of a session, one `Record` per line, and the fold a restarted daemon (or an offline `ls`)
//! reads a session's last known shape from. Pure data: `journal.rs` reads and writes the files.

use std::collections::BTreeMap;

use ccm_domain::session::Provider;
use serde::{Deserialize, Serialize};

use super::Millis;
use super::session::{Outcome, Session};
use crate::protocol::{SendAction, State, WatchKind};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub at_ms: Millis,
    #[serde(flatten)]
    pub entry: Entry,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Entry {
    Spawned {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        automation: Option<crate::protocol::Attempt>,
        provider: Provider,
        cwd: String,
        model: Option<String>,
        effort: Option<String>,
        parent: Option<String>,
    },
    /// A session first hosted here by resuming it from disk.
    Known {
        provider: Provider,
        cwd: String,
    },
    /// A copy of `from`, and what it runs on.
    Forked {
        from: String,
        provider: Provider,
        cwd: String,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
        #[serde(default)]
        parent: Option<String>,
        /// As `Session::seeded`: false for a copy the app ran before this was journaled.
        #[serde(default)]
        seeded: bool,
    },
    Sent {
        prompt: String,
        action: SendAction,
        /// A `send --model` or `--effort` override, which every later start keeps.
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
    },
    /// What an OpenCode session said it runs on, which only its host hears.
    Settings {
        model: Option<String>,
        effort: Option<String>,
    },
    State {
        state: State,
    },
    Reply {
        text: String,
    },
    Note {
        text: String,
    },
    Card {
        text: String,
    },
    Tool {
        name: String,
    },
    Step {
        label: String,
    },
    Answered {
        request: String,
    },
    /// A spawn refused after its CLI started (an unlisted model) or that never finished starting.
    Refused {
        why: String,
    },
    /// A stop the CLI ignored past its grace ended the host.
    Escalated,
    /// The idle TTL ended the host.
    Reaped,
    /// A daemon of an older build ended the host as it retired.
    Retired,
    /// A restarted daemon found this turn running or asking: it was not replayed.
    Interrupted,
    /// The turn failed or its CLI died, and why: what a restart reports for it.
    Failed {
        why: String,
    },
    FailureCleared,
    TurnInterrupted,
    /// The journal continues under the CLI's own id.
    Rekeyed {
        to: String,
    },
    /// Travels with the journal through every later rename.
    RekeyedFrom {
        from: String,
    },
}

impl Entry {
    pub(super) fn settings(session: &Session) -> Entry {
        Entry::Settings {
            model: session.model.clone(),
            effort: session.effort.clone(),
        }
    }

    /// The entry for a `watch` line, so the journal holds what any watcher saw.
    pub fn said(kind: WatchKind, text: &str) -> Entry {
        let text = text.to_owned();
        match kind {
            WatchKind::State => Entry::State {
                state: state_of(&text),
            },
            WatchKind::Tool => Entry::Tool { name: text },
            WatchKind::Step => Entry::Step { label: text },
            WatchKind::Reply => Entry::Reply { text },
            WatchKind::Note => Entry::Note { text },
            WatchKind::Card => Entry::Card { text },
        }
    }
}

fn state_of(name: &str) -> State {
    [
        State::AwaitingInput,
        State::Failed,
        State::Starting,
        State::Running,
        State::BackgroundWork,
        State::Idle,
        State::Cold,
    ]
    .into_iter()
    .find(|s| super::session::state_name(*s) == name)
    .unwrap_or_default()
}

const TURN_CUT: &str = "the daemon stopped while this turn ran; it was not replayed";
const CARD_CUT: &str =
    "the daemon stopped while this session waited on an answer; its question was not replayed";

/// A session's last known shape, from its journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recovered {
    pub session: String,
    pub aliases: Vec<String>,
    pub provider: Provider,
    pub cwd: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// As `Session::seeded`.
    pub seeded: bool,
    pub automation: Option<crate::protocol::Attempt>,
    pub interrupted: bool,
    pub parent: Option<String>,
    /// The last state journaled.
    pub last: State,
    pub failure: Option<String>,
    /// `failure` came from a restart cutting the turn off, which reads as the host dying.
    pub died: bool,
    /// Last session activity for listing order, excluding rekeys and recovery markers.
    pub at_ms: Millis,
}

impl Recovered {
    pub(crate) fn into_session(self) -> Session {
        let outcome = self.outcome();
        let failed = self.cut_off().is_some()
            || self.last == State::Failed
            || (self.last == State::BackgroundWork && self.failure.is_some());
        let mut session = Session::new(self.session, self.provider, self.cwd, self.at_ms);
        session.outcome = outcome;
        session.recovered_failure = failed;
        session.model = self.model;
        session.effort = self.effort;
        session.seeded = self.seeded;
        session.automation = self.automation;
        session.interrupted = self.interrupted;
        session.parent = self.parent;
        session
    }

    /// Why a restart cuts this session off: a turn or question dies unreplayed, but background work outliving a
    /// finished turn leaves that turn's outcome standing.
    pub fn cut_off(&self) -> Option<&'static str> {
        match self.last {
            State::Starting | State::Running => Some(TURN_CUT),
            State::AwaitingInput => Some(CARD_CUT),
            State::BackgroundWork | State::Failed | State::Idle | State::Cold => None,
        }
    }

    /// What `wait` reports for the session once a restarted daemon holds it.
    pub fn outcome(&self) -> Outcome {
        match (self.cut_off(), &self.failure) {
            (Some(why), _) => Outcome::HostDied(why.to_owned()),
            (None, Some(why)) if self.died => Outcome::HostDied(why.clone()),
            (None, Some(why)) => Outcome::Failed(why.clone()),
            (None, None) if self.last == State::Failed => Outcome::Failed("the turn failed".into()),
            (None, None) => Outcome::Done,
        }
    }
}

pub fn fold(journals: impl IntoIterator<Item = (String, Vec<Record>)>) -> Vec<Recovered> {
    let mut histories = Histories::default();
    for (id, records) in journals {
        histories.add(id, &records);
    }
    histories.resolve()
}

#[derive(Default)]
pub(crate) struct Histories {
    pub sessions: BTreeMap<String, Recovered>,
    pub forwards: BTreeMap<String, String>,
}

impl Histories {
    pub fn add(&mut self, id: String, records: &[Record]) {
        if let Some(session) = fold_session(&id, records, &mut self.forwards) {
            self.sessions.insert(id, session);
        }
    }

    fn canonical<'a>(&'a self, id: &'a str) -> &'a str {
        let to = super::current(&self.forwards, id);
        if self.sessions.contains_key(to) {
            to
        } else {
            id
        }
    }

    /// A forwarding source can hold the only Spawned entry when the destination already had a journal.
    pub fn spawn_parents(&self) -> BTreeMap<&str, &str> {
        let mut parents = BTreeMap::new();
        for (id, session) in &self.sessions {
            if let Some(parent) = &session.parent {
                let child = self.canonical(id);
                if child == id {
                    parents.insert(child, self.canonical(parent));
                } else {
                    parents
                        .entry(child)
                        .or_insert_with(|| self.canonical(parent));
                }
            }
        }
        parents
    }

    // A child can precede its parent on disk.
    pub fn resolve(self) -> Vec<Recovered> {
        let Self {
            forwards,
            mut sessions,
        } = self;
        // Only a real destination can supersede a source that still has history.
        let mut aliases = BTreeMap::new();
        for from in forwards.keys() {
            let to = super::current(&forwards, from);
            let automation = sessions.get(from).and_then(|s| s.automation.clone());
            if from != to
                && let Some(target) = sessions.get_mut(to)
            {
                target.automation = target.automation.take().or(automation);
                target.aliases.push(from.clone());
                aliases.insert(from.as_str(), to);
                sessions.remove(from);
            }
        }
        for session in sessions.values_mut() {
            if let Some(parent) = &mut session.parent
                && let Some(native) = aliases.get(parent.as_str())
            {
                *parent = (*native).to_owned();
            }
        }
        sessions.into_values().collect()
    }
}

fn fold_session(
    session: &str,
    records: &[Record],
    forwards: &mut BTreeMap<String, String>,
) -> Option<Recovered> {
    let mut found: Option<Recovered> = None;
    for record in records {
        match &record.entry {
            Entry::Rekeyed { to } if to != session => {
                forwards.insert(session.to_owned(), to.clone());
                continue;
            }
            Entry::RekeyedFrom { from } if from != session => {
                forwards.insert(from.clone(), session.to_owned());
                continue;
            }
            Entry::Rekeyed { .. } | Entry::RekeyedFrom { .. } => continue,
            _ => {}
        }
        // A refused spawn left no session: anything journaled under the id after it starts afresh.
        if matches!(record.entry, Entry::Refused { .. }) {
            found = None;
            continue;
        }
        if let Entry::Spawned { provider, cwd, .. }
        | Entry::Forked { provider, cwd, .. }
        | Entry::Known { provider, cwd } = &record.entry
            && found
                .as_ref()
                .is_none_or(|r| r.provider != *provider || r.cwd != *cwd)
        {
            found = Some(Recovered {
                session: session.to_owned(),
                aliases: Vec::new(),
                provider: *provider,
                cwd: cwd.clone(),
                model: None,
                effort: None,
                seeded: false,
                automation: found.as_ref().and_then(|r| r.automation.clone()),
                interrupted: false,
                parent: found.and_then(|r| r.parent),
                last: State::Cold,
                failure: None,
                died: false,
                at_ms: record.at_ms,
            });
        }
        let Some(r) = found.as_mut() else { continue };
        if !matches!(record.entry, Entry::Interrupted) {
            r.at_ms = record.at_ms;
        }
        match &record.entry {
            Entry::Spawned {
                model,
                effort,
                parent,
                automation,
                ..
            } => {
                (r.model, r.effort, r.parent, r.automation) = (
                    model.clone(),
                    effort.clone(),
                    parent.clone(),
                    automation.clone(),
                )
            }
            Entry::Forked {
                model,
                effort,
                parent,
                seeded,
                ..
            } => {
                (r.model, r.effort, r.parent) = (model.clone(), effort.clone(), parent.clone());
                r.seeded = *seeded;
            }
            Entry::TurnInterrupted => r.interrupted = true,
            Entry::State { state } => {
                r.last = *state;
                if matches!(state, State::Starting | State::Running) {
                    r.interrupted = false;
                }
                // Detached work can outlive a failed turn, including while it asks for input.
                if matches!(state, State::Starting | State::Running | State::Idle) {
                    r.failure = None;
                }
            }
            Entry::Failed { why } => (r.failure, r.died) = (Some(why.clone()), false),
            Entry::FailureCleared => r.failure = None,
            Entry::Sent {
                action,
                model,
                effort,
                ..
            } => {
                r.interrupted = false;
                // `Sent` is journaled before the state it moves to, so a daemon stopping between them still cuts the
                // turn off; a detached card keeps the session AwaitingInput through the start of a turn.
                match action {
                    SendAction::Resumed => (r.last, r.failure) = (State::Starting, None),
                    SendAction::Started if r.last == State::AwaitingInput => r.failure = None,
                    SendAction::Started => (r.last, r.failure) = (State::Running, None),
                    SendAction::Queued | SendAction::Steered | SendAction::Interrupted => {}
                }
                // As `Session::takes_settings`: an OpenCode session that starts says what it took.
                let took = r.provider != Provider::OpenCode || *action != SendAction::Resumed;
                if took && model.is_some() {
                    r.model.clone_from(model);
                }
                let seeded = std::mem::take(&mut r.seeded);
                if took && (effort.is_some() || seeded && model.is_some()) {
                    r.effort.clone_from(effort);
                }
            }
            Entry::Settings { model, effort } => {
                (r.model, r.effort) = (model.clone(), effort.clone());
            }
            // An older daemon also cut off finished turns still running background work: their outcome stands.
            Entry::Interrupted => {
                if let Some(why) = r.cut_off() {
                    (r.last, r.failure, r.died) = (State::Failed, Some(why.to_owned()), true);
                }
            }
            _ => {}
        }
    }
    found
}
