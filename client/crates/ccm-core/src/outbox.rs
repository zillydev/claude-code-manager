//! The event queue and wakers every backend shares.

use std::sync::{Mutex, PoisonError};

use crate::{Event, Waker};

#[derive(Default)]
pub(crate) struct Outbox {
    events: Mutex<Vec<Event>>,
    wakers: Mutex<Vec<Waker>>,
}

impl Outbox {
    pub(crate) fn add_waker(&self, waker: Waker) {
        self.wakers.lock().unwrap_or_else(PoisonError::into_inner).push(waker);
    }

    /// Queues `events`, then wakes every listener once.
    pub(crate) fn push(&self, events: impl IntoIterator<Item = Event>) {
        self.events.lock().unwrap_or_else(PoisonError::into_inner).extend(events);
        let wakers = self.wakers.lock().unwrap_or_else(PoisonError::into_inner).clone();
        for wake in wakers {
            wake();
        }
    }

    pub(crate) fn drain(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.lock().unwrap_or_else(PoisonError::into_inner))
    }
}
