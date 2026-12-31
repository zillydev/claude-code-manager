//! The event queue and wakers every backend shares.

use std::sync::Mutex;

use crate::util::lock;
use crate::{Event, Waker};

#[derive(Default)]
pub(crate) struct Outbox {
    events: Mutex<Vec<Event>>,
    wakers: Mutex<Vec<Waker>>,
}

/// Whether `event` says all there is of what it tells, so a later one of its kind makes it worthless.
fn is_snapshot(event: &Event) -> bool {
    matches!(
        event,
        Event::Sessions(_) | Event::Warnings(_) | Event::Tools { .. } | Event::Projects(_) | Event::Automations(_) | Event::Todos(_)
    )
}

/// Queues `event` in place of the snapshot it supersedes. One with anything but snapshots after it stays, since what
/// follows may name what only it lists.
fn queue(events: &mut Vec<Event>, event: Event) {
    if is_snapshot(&event) {
        let kind = std::mem::discriminant(&event);
        let run = events.iter().rev().take_while(|e| is_snapshot(e)).position(|e| std::mem::discriminant(e) == kind);
        if let Some(back) = run {
            events.remove(events.len() - 1 - back);
        }
    }
    events.push(event);
}

impl Outbox {
    pub(crate) fn add_waker(&self, waker: Waker) {
        lock(&self.wakers).push(waker);
    }

    /// Queues `events`, then wakes every listener once. The snapshots a poller sends never pile up while nobody drains.
    pub(crate) fn push(&self, events: impl IntoIterator<Item = Event>) {
        let mut queued = lock(&self.events);
        for event in events {
            queue(&mut queued, event);
        }
        drop(queued);
        let wakers = lock(&self.wakers).clone();
        for wake in wakers {
            wake();
        }
    }

    pub(crate) fn drain(&self) -> Vec<Event> {
        std::mem::take(&mut *lock(&self.events))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snapshot_replaces_the_one_before_it_unless_an_answer_stands_between() {
        let outbox = Outbox::default();
        let warnings = |text: &str| Event::Warnings(vec![text.into()]);
        let tools = |n| Event::Tools { tools: vec![("Bash".into(), n)] };
        let failed = || Event::Failed { what: "x".into(), error: "y".into() };
        for n in 0..9 {
            outbox.push([warnings(&n.to_string()), tools(n)]);
        }
        assert_eq!(outbox.drain(), [warnings("8"), tools(8)]);
        outbox.push([warnings("a"), failed(), warnings("b"), tools(1), warnings("c")]);
        assert_eq!(outbox.drain(), [warnings("a"), failed(), tools(1), warnings("c")]);
        outbox.push([failed(), failed()]);
        assert_eq!(outbox.drain(), [failed(), failed()]);
    }
}
