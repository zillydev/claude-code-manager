//! Open transcripts: each view renders once, then a `Follower` sends its deltas tagged with the view, until
//! `CloseTranscript`, a re-open of the same view number, or the quit. A delta is handed on only while its view is still
//! the open that started the follower, checked under the lock the open's `Transcript` was sent under, so no delta of a
//! superseded open ever follows the next one's `Transcript`. A session `NewSession` minted has no file until its CLI
//! takes the first prompt: it renders empty, and the poller follows it from turn 0 once discovery lists the file. An Agy
//! view's read of the database names the prompts its new user steps answer before it is sent, so no window draws one
//! both as a step and as a live prompt.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use ccm_domain::backend::transcript::{Transcript, TranscriptDelta};
use ccm_domain::{Event, SessionId};

use crate::outbox::Outbox;
use crate::store::{Follower, SessionFile, Tail};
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
    /// A minted session no list showed at the open: its file is followed once one does.
    unlisted: Option<SessionId>,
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

    /// Sends `transcript`'s render as `view` and makes it the view's open, waiting for `unlisted`'s file if given; `None`
    /// once the quit closed them all.
    fn show(&self, outbox: &Outbox, view: u64, event: Event, unlisted: Option<SessionId>) -> Option<u64> {
        let mut open = lock(&self.open);
        if open.closed {
            return None;
        }
        open.opened += 1;
        let number = open.opened;
        outbox.push([event]);
        open.views.insert(view, View { open: number, follower: None, unlisted });
        Some(number)
    }

    /// Each open still waiting for its minted session's file: (view, open number, session).
    fn unlisted(&self) -> Vec<(u64, u64, SessionId)> {
        let open = lock(&self.open);
        open.views.iter().filter_map(|(view, v)| v.unlisted.clone().map(|s| (*view, v.open, s))).collect()
    }

    /// Sends `catch_up` for open `number` of `view` if it still waits for its file; true when this pass sent it, so of
    /// two passes racing only one goes on to follow.
    fn listed(&self, outbox: &Outbox, view: u64, number: u64, catch_up: TranscriptDelta) -> bool {
        let mut open = lock(&self.open);
        let Some(current) = open.views.get_mut(&view).filter(|v| v.open == number && v.unlisted.is_some()) else { return false };
        current.unlisted = None;
        outbox.push([Event::TranscriptDelta { view, delta: catch_up }]);
        true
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
        let Some(row) = self.row(session) else {
            let Some((provider, _)) = self.watch.created(session).filter(|_| branch.is_none()) else {
                return self.failed("open transcript", format!("no session {session} is listed"));
            };
            let fresh = Event::Transcript { view, transcript: Transcript::fresh(session.clone(), provider) };
            self.views.show(&self.outbox, view, fresh, Some(session.clone()));
            return;
        };
        let opened = match self.store.open(&SessionFile::from(&row), branch) {
            Ok(opened) => opened,
            Err(error) => return self.failed("open transcript", error),
        };
        self.name_prompts(session, opened.tail.as_ref());
        let shown = Event::Transcript { view, transcript: opened.transcript };
        let Some(number) = self.views.show(&self.outbox, view, shown, None) else { return };
        if let Some(tail) = opened.tail {
            self.follow(view, number, session, tail);
        }
    }

    /// Follows each open of a minted session once discovery lists its file: one delta from turn 0, then its follower.
    pub(super) fn follow_listed(&self) {
        for (view, number, session) in self.views.unlisted() {
            let Some(row) = self.listed(&session) else { continue };
            // A file caught mid-write is tried again on the next pass.
            let Ok(opened) = self.store.open(&SessionFile::from(&row), None) else { continue };
            self.name_prompts(&session, opened.tail.as_ref());
            if self.views.listed(&self.outbox, view, number, opened.transcript.catch_up())
                && let Some(tail) = opened.tail
            {
                self.follow(view, number, &session, tail);
            }
        }
    }

    /// Hands `tail`'s deltas of `session` to open `number` of `view` until that open ends.
    fn follow(&self, view: u64, number: u64, session: &SessionId, tail: Tail) {
        let (views, outbox) = (Arc::clone(&self.views), Arc::clone(&self.outbox));
        let agy = matches!(tail, Tail::Agy(_)).then(|| (self.hosts.clone(), session.clone()));
        let deliver = move |delta| {
            if let Some((hosts, session)) = &agy {
                hosts.agy_steps_written(session);
            }
            views.deliver(&outbox, view, number, delta)
        };
        match Follower::start(tail, deliver) {
            Ok(follower) => self.views.attach(view, number, follower),
            Err(error) => self.failed("follow transcript", error),
        }
    }

    /// Names the prompts an Agy view's steps answer, read after `tail`'s render and before it is sent.
    fn name_prompts(&self, session: &SessionId, tail: Option<&Tail>) {
        if matches!(tail, Some(Tail::Agy(_))) {
            self.hosts.agy_steps_written(session);
        }
    }
}
