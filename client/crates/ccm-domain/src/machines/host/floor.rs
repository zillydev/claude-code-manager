//! A window's per-session filter over host envelopes. A window that attaches mid-turn resets its live state from a
//! `ChatEvent::Snapshot` and must then apply only what came after it; a successor host's events supersede its
//! predecessor's, so a late event of an older generation never lands on the new one.

use std::collections::BTreeMap;

use crate::backend::chat::{ChatEnvelope, ChatEvent};
use crate::session::SessionId;

/// The newest `{host, seq}` a window applied for one session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Floor {
    pub host: u64,
    pub seq: u64,
}

/// One window's floors, per session it shows.
#[derive(Clone, Debug, Default)]
pub struct Floors {
    floors: BTreeMap<SessionId, Floor>,
}

impl Floors {
    /// No floors: the first envelope of each session applies.
    pub fn new() -> Floors {
        Floors::default()
    }

    /// Whether the window applies `envelope`; when it does, the floor rises to it. An event applies above the floor
    /// (a newer host, or a higher seq of the same one); a snapshot also applies at it, since it replaces the window's
    /// state with the same thing rather than adding to it. An out-of-band envelope (`host` 0: no host runs) always
    /// applies and leaves the floor where it is.
    pub fn admit(&mut self, envelope: &ChatEnvelope) -> bool {
        if envelope.host == 0 {
            return true;
        }
        let at = Floor { host: envelope.host, seq: envelope.seq };
        let snapshot = matches!(envelope.event, ChatEvent::Snapshot { .. });
        let applies = match self.floors.get(&envelope.session) {
            None => true,
            Some(floor) if snapshot => at >= *floor,
            Some(floor) => at > *floor,
        };
        if applies {
            self.floors.insert(envelope.session.clone(), at);
        }
        applies
    }

    /// The newest `{host, seq}` applied for `session`.
    pub fn floor(&self, session: &SessionId) -> Option<Floor> {
        self.floors.get(session).copied()
    }

    /// The window stopped showing `session`: its next attach starts fresh.
    pub fn forget(&mut self, session: &SessionId) {
        self.floors.remove(session);
    }
}
