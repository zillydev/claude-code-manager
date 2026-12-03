//! One host per session, app-wide: who owns it, which generation runs, where it is in its life, and the numbering of
//! its events. The core calls it under one lock, so two windows racing on a session can never both spawn.

use std::collections::BTreeMap;

use crate::backend::chat::{ChatEnvelope, ChatEvent, HostPhase};
use crate::session::SessionId;

/// A window's claim on a session's host, before it sends.
#[derive(Clone, Debug, PartialEq)]
pub enum Claim {
    /// No host runs: start one as generation `host`. `starting` (`Phase::Starting`, seq 1) is its first event.
    Spawn { host: u64, starting: Box<ChatEnvelope> },
    /// This window's host is up (or starting): hand it the input.
    Reuse { host: u64 },
    /// Another window's host owns the session.
    Busy { owner: String },
    /// The previous host is being torn down or has not been released: claim again after `release`.
    Wait,
}

/// A host the registry moved to `Closing`: the core tears down `host` and forwards `envelope` (`Phase::Closing`).
#[derive(Clone, Debug, PartialEq)]
pub struct Closing {
    pub session: SessionId,
    pub host: u64,
    pub envelope: ChatEnvelope,
}

/// What the registry holds for one session's host until it is released.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostSlot {
    /// The generation: new and larger for every spawn, app-wide.
    pub host: u64,
    /// The key of the window that claimed it.
    pub owner: String,
    /// `Starting`, `Live`, `Closing` or `Exited`; a released host has no slot.
    pub phase: HostPhase,
    /// The last seq given to this host's events.
    pub seq: u64,
    /// Whether the CLI has said anything; a host that exits before that never started.
    pub heard: bool,
}

/// Every session's host, app-wide, and the generation counter they share.
#[derive(Clone, Debug, Default)]
pub struct HostRegistry {
    slots: BTreeMap<SessionId, HostSlot>,
    last_host: u64,
}

impl HostRegistry {
    /// An empty registry: no session has a host.
    pub fn new() -> HostRegistry {
        HostRegistry::default()
    }

    /// Decides what `window`'s send to `session` does. Only `Spawn` changes the registry.
    pub fn claim(&mut self, session: &SessionId, window: &str) -> Claim {
        match self.slots.get(session) {
            Some(slot) if matches!(slot.phase, HostPhase::Closing | HostPhase::Exited) => Claim::Wait,
            Some(slot) if slot.owner == window => Claim::Reuse { host: slot.host },
            Some(slot) => Claim::Busy { owner: slot.owner.clone() },
            None => {
                self.last_host += 1;
                let host = self.last_host;
                let slot = HostSlot { host, owner: window.to_string(), phase: HostPhase::Starting, seq: 0, heard: false };
                let slot = self.slots.entry(session.clone()).or_insert(slot);
                let starting = stamp(session, slot, ChatEvent::Phase { phase: HostPhase::Starting });
                Claim::Spawn { host, starting: Box::new(starting) }
            }
        }
    }

    /// The driver for `host` never started (no `Exit` will come): free the session at once.
    pub fn spawn_failed(&mut self, session: &SessionId, host: u64) -> bool {
        let current = self.slots.get(session).is_some_and(|slot| slot.host == host);
        if current {
            self.slots.remove(session);
        }
        current
    }

    /// Numbers one driver event of `host`. Events of a host that is not the session's current one, or that come after
    /// its `Exit`, are dropped. The registry authors every `Phase`: a driver's own is dropped, the first thing a
    /// starting host says is preceded by `Phase::Live`, and `Exit` is completed with what only the registry knows
    /// (`closed`: the client took the host first; `at_start`: it never said anything).
    pub fn observe(&mut self, session: &SessionId, host: u64, event: ChatEvent) -> Vec<ChatEnvelope> {
        let Some(slot) = self.slots.get_mut(session) else { return Vec::new() };
        if slot.host != host || slot.phase == HostPhase::Exited {
            return Vec::new();
        }
        match event {
            ChatEvent::Phase { .. } => Vec::new(),
            ChatEvent::Exit { mut exit } => {
                exit.closed |= slot.phase == HostPhase::Closing;
                exit.at_start |= !slot.heard;
                slot.phase = HostPhase::Exited;
                vec![stamp(session, slot, ChatEvent::Exit { exit })]
            }
            event => {
                slot.heard = true;
                let mut out = Vec::with_capacity(2);
                if slot.phase == HostPhase::Starting {
                    slot.phase = HostPhase::Live;
                    out.push(stamp(session, slot, ChatEvent::Phase { phase: HostPhase::Live }));
                }
                out.push(stamp(session, slot, event));
                out
            }
        }
    }

    /// The client ends the session's host (Close): it moves to `Closing` until its `Exit`, and a claim waits meanwhile.
    /// `None` when nothing runs or it is already closing or gone.
    pub fn close(&mut self, session: &SessionId) -> Option<Closing> {
        let slot = self.slots.get_mut(session)?;
        if !matches!(slot.phase, HostPhase::Starting | HostPhase::Live) {
            return None;
        }
        slot.phase = HostPhase::Closing;
        let envelope = stamp(session, slot, ChatEvent::Phase { phase: HostPhase::Closing });
        Some(Closing { session: session.clone(), host: slot.host, envelope })
    }

    /// A window closed: every host it owns starts closing.
    pub fn close_window(&mut self, window: &str) -> Vec<Closing> {
        let owned: Vec<SessionId> = self.slots.iter().filter(|(_, slot)| slot.owner == window).map(|(id, _)| id.clone()).collect();
        owned.iter().filter_map(|session| self.close(session)).collect()
    }

    /// The app quits: every host starts closing.
    pub fn close_all(&mut self) -> Vec<Closing> {
        let all: Vec<SessionId> = self.slots.keys().cloned().collect();
        all.iter().filter_map(|session| self.close(session)).collect()
    }

    /// Frees the session once `host`'s `Exit` was numbered (so every window hears it before a successor starts).
    /// Refused for any other generation or before the exit.
    pub fn release(&mut self, session: &SessionId, host: u64) -> bool {
        let done = self.slots.get(session).is_some_and(|slot| slot.host == host && slot.phase == HostPhase::Exited);
        if done {
            self.slots.remove(session);
        }
        done
    }

    /// Numbers an event the client authors about `session` (a refusal, prompts handed back): the next seq of its current
    /// host, whatever its phase, so it lands in order with the driver's. With no host it is out of band (`host` 0, seq 0),
    /// which `Floors` always admits.
    pub fn note(&mut self, session: &SessionId, event: ChatEvent) -> ChatEnvelope {
        match self.slots.get_mut(session) {
            Some(slot) => stamp(session, slot, event),
            None => ChatEnvelope { session: session.clone(), host: 0, seq: 0, event },
        }
    }

    /// The CLI named the session `to` (agy mints its own id): the host, its generation and numbering move there. Refused
    /// when `from` has no host or `to` already has one.
    pub fn rekey(&mut self, from: &SessionId, to: &SessionId) -> bool {
        if from == to || self.slots.contains_key(to) {
            return false;
        }
        let Some(slot) = self.slots.remove(from) else { return false };
        self.slots.insert(to.clone(), slot);
        true
    }

    /// Wraps a `ChatEvent::Snapshot` of `host` at the seq it covers, without taking a new one: a window applying it
    /// then admits only the events above.
    pub fn snapshot(&self, session: &SessionId, host: u64, event: ChatEvent) -> Option<ChatEnvelope> {
        let slot = self.slots.get(session).filter(|slot| slot.host == host)?;
        Some(ChatEnvelope { session: session.clone(), host, seq: slot.seq, event })
    }

    /// The session's phase; `None` once released or never started.
    pub fn phase(&self, session: &SessionId) -> HostPhase {
        self.slots.get(session).map_or(HostPhase::None, |slot| slot.phase)
    }

    /// The session's host until it is released.
    pub fn slot(&self, session: &SessionId) -> Option<&HostSlot> {
        self.slots.get(session)
    }

    /// Every session with a host not yet released, in session order.
    pub fn slots(&self) -> impl Iterator<Item = (&SessionId, &HostSlot)> {
        self.slots.iter()
    }
}

fn stamp(session: &SessionId, slot: &mut HostSlot, event: ChatEvent) -> ChatEnvelope {
    slot.seq += 1;
    ChatEnvelope { session: session.clone(), host: slot.host, seq: slot.seq, event }
}
