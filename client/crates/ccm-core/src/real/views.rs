//! Open transcripts: each view renders once, then a `Follower` sends its deltas tagged with the view, until
//! `CloseTranscript`, a re-open of the same view number, or the quit. A delta is handed on only while its view is still
//! the open that started the follower, checked under the lock the open's `Transcript` was sent under, so no delta of a
//! superseded open ever follows the next one's `Transcript`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use ccm_domain::backend::transcript::TranscriptDelta;
use ccm_domain::{Event, SessionId};

use crate::outbox::Outbox;
use crate::store::{Follower, SessionFile};
use crate::util::lock;

use super::shared::Shared;

#[derive(Default)]
pub(super) struct Views {
    open: Mutex<Open>,
}

#[derive(Default)]
struct Open {
    views: BTreeMap<u64, View>,
    /// Numbers each open, so a follower knows whether its open is still the view's.
    opened: u64,
    /// The quit ran: nothing opens again.
    closed: bool,
}

struct View {
    open: u64,
    follower: Option<Follower>,
}

impl Views {
    /// Ends `view`'s follower, if any.
    pub(super) fn close(&self, view: u64) {
        let gone = lock(&self.open).views.remove(&view);
        drop(gone);
    }

    /// Ends every follower; later opens render nothing.
    pub(super) fn close_all(&self) {
        let gone = {
            let mut open = lock(&self.open);
            open.closed = true;
            std::mem::take(&mut open.views)
        };
        drop(gone);
    }

    /// Sends `transcript`'s render as `view` and makes it the view's open; `None` once the quit closed them all.
    fn show(&self, outbox: &Outbox, view: u64, event: Event) -> Option<u64> {
        let mut open = lock(&self.open);
        if open.closed {
            return None;
        }
        open.opened += 1;
        let number = open.opened;
        outbox.push([event]);
        open.views.insert(view, View { open: number, follower: None });
        Some(number)
    }

    /// Hands `follower` to `view` while open `number` is still its open; else it ends here.
    fn attach(&self, view: u64, number: u64, follower: Follower) {
        let mut open = lock(&self.open);
        let Some(current) = open.views.get_mut(&view).filter(|v| v.open == number) else {
            drop(open);
            return drop(follower);
        };
        current.follower = Some(follower);
    }

    /// Sends `delta` for open `number` of `view`; false once that open is gone, which ends its follower.
    fn deliver(&self, outbox: &Outbox, view: u64, number: u64, delta: TranscriptDelta) -> bool {
        let open = lock(&self.open);
        if open.views.get(&view).is_none_or(|v| v.open != number) {
            return false;
        }
        outbox.push([Event::TranscriptDelta { view, delta }]);
        true
    }
}

impl Shared {
    /// Renders `session` (or its rewound `branch`) as `view` and follows it; a branch is read-only, so not followed.
    pub(super) fn open_transcript(&self, view: u64, session: &SessionId, branch: Option<&str>) {
        self.views.close(view);
        let Some(row) = self.row(session) else { return self.failed("open transcript", format!("no session {session} is listed")) };
        let opened = match self.store.open(&SessionFile::from(&row), branch) {
            Ok(opened) => opened,
            Err(error) => return self.failed("open transcript", error),
        };
        let Some(number) = self.views.show(&self.outbox, view, Event::Transcript { view, transcript: opened.transcript }) else { return };
        let Some(tail) = opened.tail else { return };
        let (views, outbox) = (Arc::clone(&self.views), Arc::clone(&self.outbox));
        match Follower::start(tail, move |delta| views.deliver(&outbox, view, number, delta)) {
            Ok(follower) => self.views.attach(view, number, follower),
            Err(error) => self.failed("follow transcript", error),
        }
    }
}
