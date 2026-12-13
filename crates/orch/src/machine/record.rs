//! What the journal keeps of a session, one `Record` per line, and the fold a restarted daemon (or an offline `ls`)
//! reads a session's last known shape from. Pure data: `journal.rs` reads and writes the files.

use ccm_domain::session::Provider;
use serde::{Deserialize, Serialize};

use super::Millis;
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
    Sent {
        prompt: String,
        action: SendAction,
        /// A `send --model` or `--effort` override, which every later start keeps.
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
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
    /// A restarted daemon found this turn running: it was not replayed.
    Interrupted,
    /// The turn failed or its CLI died, and why: what a restart reports for it.
    Failed {
        why: String,
    },
    /// The journal continues under the CLI's own id.
    Rekeyed {
        to: String,
    },
}

impl Entry {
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

/// Why a turn a restarted daemon found running reads as failed.
pub const INTERRUPTED: &str = "the daemon stopped while this turn ran; it was not replayed";

/// A session's last known shape, from its journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recovered {
    pub session: String,
    pub provider: Provider,
    pub cwd: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub parent: Option<String>,
    /// The last state journaled.
    pub last: State,
    pub reply: Option<String>,
    pub failure: Option<String>,
    /// When the last record was written.
    pub at_ms: Millis,
}

/// Folds `session`'s records, oldest first; `None` when they never say which provider and folder it runs in.
pub fn fold(session: &str, records: &[Record]) -> Option<Recovered> {
    let mut found: Option<Recovered> = None;
    for record in records {
        // A refused spawn left no session: anything journaled under the id after it starts afresh.
        if matches!(record.entry, Entry::Refused { .. }) {
            found = None;
            continue;
        }
        if let Entry::Spawned { provider, cwd, .. } | Entry::Known { provider, cwd } = &record.entry
            && found.is_none()
        {
            found = Some(Recovered {
                session: session.to_owned(),
                provider: *provider,
                cwd: cwd.clone(),
                model: None,
                effort: None,
                parent: None,
                last: State::Cold,
                reply: None,
                failure: None,
                at_ms: record.at_ms,
            });
        }
        let Some(r) = found.as_mut() else { continue };
        r.at_ms = record.at_ms;
        match &record.entry {
            Entry::Spawned {
                model,
                effort,
                parent,
                ..
            } => (r.model, r.effort, r.parent) = (model.clone(), effort.clone(), parent.clone()),
            Entry::State { state } => {
                r.last = *state;
                // A turn starting makes the last one's reply and failure old news, as it does live.
                if matches!(state, State::Starting | State::Running) {
                    (r.failure, r.reply) = (None, None);
                }
                // Only a turn that ended well lands in these: whatever failed before it is over.
                if matches!(state, State::Idle | State::BackgroundWork) {
                    r.failure = None;
                }
            }
            Entry::Reply { text } => r.reply = Some(text.clone()),
            Entry::Failed { why } => r.failure = Some(why.clone()),
            Entry::Sent { model, effort, .. } => {
                if model.is_some() {
                    r.model.clone_from(model);
                }
                if effort.is_some() {
                    r.effort.clone_from(effort);
                }
            }
            Entry::Interrupted => {
                r.last = State::Failed;
                r.failure = Some(INTERRUPTED.to_owned());
            }
            _ => {}
        }
    }
    found
}
