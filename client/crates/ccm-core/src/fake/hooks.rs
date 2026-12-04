//! What tests reach a fake driver through: hold a named point so the driver stops there until released, inject an event
//! or an exit, and wait (on a condvar, never a sleep) until a driver is parked somewhere with every input taken.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ccm_domain::SessionId;
use ccm_domain::backend::chat::{ChatEvent, HostExit};

use super::driver::{Emitter, Msg};
use crate::util::{lock, wait};

/// Before `Phase::Live`.
pub const LIVE: &str = "live";
/// Mid-block: after the middle delta of every block. `stream-<k>` names only the turn's k-th block (from 0).
pub const STREAM: &str = "stream";
/// After a block's `BlockStop`, before its line is written and `Settled` names it; after a local command's printed
/// output, before its line is written.
pub const SETTLE: &str = "settle";
/// Before a turn that played out ends (`TurnEnded`).
pub const TURN_END: &str = "turn-end";
/// A Stop was read: before the stopped turn's card is cancelled and the turn ends.
pub const CUT: &str = "cut";
/// Agy only: between `session/cancel` and the prompt RPC's reply that ends the stopped turn.
pub const CANCEL_REPLY: &str = "cancel-reply";
/// Parked on an open card until it is answered, cancelled or the turn stops; never held, always parks.
pub const ASK: &str = "ask";
/// Waiting for input with no turn running; never held.
pub const IDLE: &str = "idle";
/// The driver has ended (its `Exit` sent); never held.
pub const EXITED: &str = "exited";

/// Shared by a factory and every driver it starts: clones reach the same drivers. Holds may be set before a driver starts.
#[derive(Clone, Default)]
pub struct FakeHooks(Arc<Hub>);

#[derive(Default)]
struct Hub {
    state: Mutex<HubState>,
    changed: Condvar,
}

#[derive(Default)]
struct HubState {
    held: BTreeSet<(SessionId, String)>,
    slots: BTreeMap<SessionId, Slot>,
}

/// The session's newest driver.
#[derive(Default)]
struct Slot {
    parked: Option<String>,
    /// Inputs sent to it and inputs it took: a wait holds only once they match, so no input is still in flight.
    sent: u64,
    taken: u64,
    link: Option<(Arc<Emitter>, Sender<Msg>)>,
}

impl FakeHooks {
    pub fn new() -> FakeHooks {
        FakeHooks::default()
    }

    /// Makes `session`'s driver stop at `point` (every time it reaches it) until `release`.
    pub fn hold(&self, session: &SessionId, point: &str) {
        self.lock().held.insert((session.clone(), point.to_owned()));
    }

    /// Lets `session`'s driver past `point` again; one parked there goes on.
    pub fn release(&self, session: &SessionId, point: &str) {
        let mut state = self.lock();
        state.held.remove(&(session.clone(), point.to_owned()));
        if let Some(slot) = state.slots.get_mut(session) {
            // A waiter must not take the driver for parked here before it has moved on.
            if slot.parked.as_deref() == Some(point) {
                slot.parked = None;
            }
            wake(slot);
        }
        drop(state);
        self.0.changed.notify_all();
    }

    /// Sends `event` to `session`'s driver's sink, in order with its own; false when no driver runs.
    pub fn inject_event(&self, session: &SessionId, event: ChatEvent) -> bool {
        self.emitter(session).is_some_and(|e| e.emit(event))
    }

    /// Ends `session`'s driver as if its CLI died with `exit`: the `Exit` is the last event it sends.
    pub fn inject_exit(&self, session: &SessionId, exit: HostExit) -> bool {
        let Some(emitter) = self.emitter(session) else { return false };
        // Cleared before the exit, so the worker's own `EXITED` always lands after it.
        if let Some(slot) = self.lock().slots.get_mut(session) {
            slot.parked = None;
        }
        let sent = emitter.emit(ChatEvent::Exit { exit });
        if let Some(slot) = self.lock().slots.get_mut(session) {
            wake(slot);
        }
        sent
    }

    /// Whether a driver ever started for `session`: only then does a wait for it end before its timeout.
    pub fn started(&self, session: &SessionId) -> bool {
        self.lock().slots.contains_key(session)
    }

    /// Where `session`'s driver is parked now, if anywhere.
    pub fn parked(&self, session: &SessionId) -> Option<String> {
        self.lock().slots.get(session).and_then(|s| s.parked.clone())
    }

    /// Waits until `session`'s driver is parked at `point` with every input taken; false past `timeout`.
    pub fn wait_parked(&self, session: &SessionId, point: &str, timeout: Duration) -> bool {
        self.wait(session, timeout, |at| at == point).is_some()
    }

    /// Waits until `session`'s driver is parked anywhere with every input taken, and names where.
    pub fn wait_settled(&self, session: &SessionId, timeout: Duration) -> Option<String> {
        self.wait(session, timeout, |_| true)
    }

    fn wait(&self, session: &SessionId, timeout: Duration, want: impl Fn(&str) -> bool) -> Option<String> {
        let deadline = Instant::now() + timeout;
        let mut state = self.lock();
        loop {
            // A driver whose `Exit` went out only counts once its worker has ended.
            if let Some(slot) = state.slots.get(session)
                && let Some(at) = slot.parked.as_deref().filter(|at| want(at))
                && (at == EXITED || (slot.sent == slot.taken && slot.link.as_ref().is_some_and(|(e, _)| !e.is_gone())))
            {
                return Some(at.to_owned());
            }
            let left = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?;
            state = wait(&self.0.changed, state, left);
        }
    }

    fn lock(&self) -> MutexGuard<'_, HubState> {
        lock(&self.0.state)
    }

    fn emitter(&self, session: &SessionId) -> Option<Arc<Emitter>> {
        self.lock().slots.get(session).and_then(|s| s.link.as_ref()).map(|(e, _)| Arc::clone(e))
    }

    /// Parks `emitter`'s driver at `point` if it is held, under one lock so a release can never slip between; whether
    /// it parked.
    pub(super) fn park_if_held(&self, session: &SessionId, emitter: &Arc<Emitter>, point: &str) -> bool {
        let mut state = self.lock();
        let held = state.held.contains(&(session.clone(), point.to_owned()));
        let parked = match current(&mut state, session, emitter) {
            Some(slot) if held => {
                slot.parked = Some(point.to_owned());
                true
            }
            _ => false,
        };
        drop(state);
        self.0.changed.notify_all();
        parked
    }

    /// A new driver for `session` replaces any older one.
    pub(super) fn attach(&self, session: &SessionId, emitter: Arc<Emitter>, wake: Sender<Msg>) {
        let slot = Slot { link: Some((emitter, wake)), ..Slot::default() };
        self.lock().slots.insert(session.clone(), slot);
        self.0.changed.notify_all();
    }

    /// The driver's worker ended: it parks at `EXITED` for good and lets go of its sink, as a real driver's threads do.
    pub(super) fn exited(&self, session: &SessionId, emitter: &Arc<Emitter>) {
        self.update(session, emitter, |slot| {
            slot.parked = Some(EXITED.to_owned());
            slot.link = None;
        });
    }

    pub(super) fn set_parked(&self, session: &SessionId, emitter: &Arc<Emitter>, at: Option<&str>) {
        self.update(session, emitter, |slot| slot.parked = at.map(str::to_owned));
    }

    pub(super) fn sent(&self, session: &SessionId, emitter: &Arc<Emitter>) {
        self.update(session, emitter, |slot| slot.sent += 1);
    }

    /// The driver took an input: it is no longer parked.
    pub(super) fn taken(&self, session: &SessionId, emitter: &Arc<Emitter>) {
        self.update(session, emitter, |slot| {
            slot.taken += 1;
            slot.parked = None;
        });
    }

    /// Changes the slot only while `emitter` is still the session's newest driver.
    fn update(&self, session: &SessionId, emitter: &Arc<Emitter>, change: impl FnOnce(&mut Slot)) {
        let mut state = self.lock();
        if let Some(slot) = current(&mut state, session, emitter) {
            change(slot);
        }
        drop(state);
        self.0.changed.notify_all();
    }
}

/// `session`'s slot while `emitter` is still its newest driver.
fn current<'a>(state: &'a mut HubState, session: &SessionId, emitter: &Arc<Emitter>) -> Option<&'a mut Slot> {
    state.slots.get_mut(session).filter(|s| s.link.as_ref().is_some_and(|(e, _)| Arc::ptr_eq(e, emitter)))
}

fn wake(slot: &Slot) {
    if let Some((_, wake)) = &slot.link {
        let _ = wake.send(Msg::Wake);
    }
}
