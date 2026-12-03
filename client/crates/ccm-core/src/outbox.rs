//! The event queue and wakers every backend shares.

use std::sync::Mutex;

use crate::util::lock;
use crate::{Event, Waker};

#[derive(Default)]
pub(crate) struct Outbox {
    events: Mutex<Vec<Event>>,
    wakers: Mutex<Vec<Waker>>,
}

impl Outbox {
    pub(crate) fn add_waker(&self, waker: Waker) {
        lock(&self.wakers).push(waker);
    }

    /// Queues `events`, then wakes every listener once.
    pub(crate) fn push(&self, events: impl IntoIterator<Item = Event>) {
        lock(&self.events).extend(events);
        let wakers = lock(&self.wakers).clone();
        for wake in wakers {
            wake();
        }
    }

    pub(crate) fn drain(&self) -> Vec<Event> {
        std::mem::take(&mut *lock(&self.events))
    }
}
