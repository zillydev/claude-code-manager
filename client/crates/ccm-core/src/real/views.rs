//! Open transcripts: each view renders once, then a `Follower` sends its deltas tagged with the view, until
//! `CloseTranscript`, a re-open of the same view number, or the quit. A delta is handed on only while its view is still
//! the open that started the follower, checked under the lock the open's `Transcript` was sent under, so no delta of a
//! superseded open ever follows the next one's `Transcript`. A session `NewSession` minted has no file until its CLI
//! takes the first prompt: it renders empty, and the poller follows it from turn 0 once discovery lists the file. An Agy
//! view's read of the database names the prompts its new user steps answer before it is sent, so no window draws one
//! both as a step and as a live prompt.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::backend::transcript::{Transcript, TranscriptDelta};
use ccm_domain::{Event, Provider, SessionId};

use crate::hosts::Hosts;
use crate::outbox::Outbox;
use crate::store::{Follower, Generating, SessionFile, Tail};
use crate::util::lock;

use super::client::Shared;
use super::media::{DeltaKeys, MediaJob};

#[cfg(test)]
mod tests;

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
    /// The session the follower reads out of a database (Agy's, OpenCode's), refreshed when its hosted turn ends.
    database: Option<SessionId>,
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
        open.views.insert(view, View { open: number, follower: None, database: None, unlisted });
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
    fn attach(&self, view: u64, number: u64, follower: Follower, database: Option<SessionId>) {
        let mut open = lock(&self.open);
        let Some(current) = open.views.get_mut(&view).filter(|v| v.open == number) else {
            drop(open);
            return drop(follower);
        };
        current.follower = Some(follower);
        current.database = database;
    }

    /// `session`'s hosted turn ended or stopped: every open of it that reads a database does so again now, drawing what
    /// it left out while that streamed (and a stop's marker) without waiting for a write the watcher may never report.
    pub(super) fn refresh(&self, session: &SessionId) {
        let open = lock(&self.open);
        for view in open.views.values().filter(|v| v.database.as_ref() == Some(session)) {
            view.follower.iter().for_each(|f| f.refresh(crate::timing::AGY_END_WRITES));
        }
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
        let row = self.row(session);
        let provider = row.as_ref().map(|row| row.provider).or_else(|| self.hosts.provider(session));
        if provider == Some(Provider::OpenCode) && !self.decodes_opencode() {
            let error = format!("this app is too old to show session {session}: update it");
            return self.push([Event::TranscriptFailed { view, error }]);
        }
        let Some(row) = row else {
            if (self.watch.created(session).is_none() && !self.hosts.is_minted(session)) || branch.is_some() {
                return self.push([Event::TranscriptFailed { view, error: format!("no session {session} is listed") }]);
            }
            let fresh = Event::Transcript { view, transcript: Transcript::fresh(session.clone(), provider) };
            self.views.show(&self.outbox, view, fresh, Some(session.clone()));
            return;
        };
        let opened = match self.store.open(&SessionFile::from(&row), branch, generating(&self.hosts, session)) {
            Ok(opened) => opened,
            Err(error) => return self.push([Event::TranscriptFailed { view, error: error.to_string() }]),
        };
        self.hosts.before_disk_delta(session);
        let initial_keys = DeltaKeys::new(&opened.transcript.turns);
        let shown = Event::Transcript { view, transcript: opened.transcript };
        let Some(number) = self.views.show(&self.outbox, view, shown, None) else { return };
        if let Some(tail) = opened.tail {
            self.follow(view, number, session, row.cwd.clone(), initial_keys, tail);
        }
    }

    /// Follows each open of a minted session once discovery lists its file: one delta from turn 0, then its follower.
    pub(super) fn follow_listed(&self) {
        for (view, number, session) in self.views.unlisted() {
            let Some(row) = self.listed(&session) else { continue };
            // A file caught mid-write is tried again on the next pass.
            let Ok(opened) = self.store.open(&SessionFile::from(&row), None, generating(&self.hosts, &session)) else { continue };
            self.hosts.before_disk_delta(&session);
            let catch_up = opened.transcript.catch_up();
            let mut initial_keys = DeltaKeys::new(&[]);
            let keys = initial_keys.extract(&session, row.cwd.as_deref(), &catch_up);
            if !keys.is_empty() {
                self.media_jobs.send(MediaJob::CaptureKeys(keys)).ok();
            }
            if self.views.listed(&self.outbox, view, number, catch_up)
                && let Some(tail) = opened.tail
            {
                self.follow(view, number, &session, row.cwd.clone(), initial_keys, tail);
            }
        }
    }

    /// Hands `tail`'s deltas of `session` to open `number` of `view` until that open ends.
    fn follow(&self, view: u64, number: u64, session: &SessionId, cwd: Option<String>, mut delta_keys: DeltaKeys, tail: Tail) {
        let (views, outbox) = (Arc::clone(&self.views), Arc::clone(&self.outbox));
        let database = matches!(tail.provider(), Provider::Agy | Provider::OpenCode).then(|| session.clone());
        let (hosts, watched) = (self.hosts.clone(), session.clone());
        let (synced, delivered) = (self.hosts.clone(), session.clone());
        let media_jobs = self.media_jobs.clone();
        let deliver = move |delta: TranscriptDelta| {
            let captured = delta_keys.extract(&delivered, cwd.as_deref(), &delta);
            if !captured.is_empty() {
                media_jobs.send(MediaJob::CaptureKeys(captured)).ok();
            }
            synced.before_disk_delta(&delivered);
            views.deliver(&outbox, view, number, delta)
        };
        match Follower::start(tail, move || generating(&hosts, &watched), deliver) {
            Ok(follower) => self.views.attach(view, number, follower, database),
            Err(error) => self.failed("follow transcript", error),
        }
    }
}

/// While this app's host of `session` streams a turn, the window's live fold draws the reply agy is still writing and the
/// call OpenCode is still running, so the transcript leaves that row out until it is finished, when its driver settles
/// the live blocks on it before the delta goes (`Hosts::before_disk_delta`). Once the turn ends or stops
/// (`Views::refresh`) the row draws however far it was written.
fn generating(hosts: &Hosts, session: &SessionId) -> Generating {
    if hosts.streams(session) { Generating::Leave } else { Generating::Draw }
}

/// Whether `event` ends what a host streamed: a turn's end or stop, the CLI's exit, Agy's detached work done.
pub(super) fn ends_stream(event: &ChatEvent) -> bool {
    matches!(event, ChatEvent::TurnEnded { .. } | ChatEvent::Exit { .. } | ChatEvent::Detached { active: false })
}
