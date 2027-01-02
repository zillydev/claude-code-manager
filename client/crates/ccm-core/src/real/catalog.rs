//! The session list: what discovery found last, re-discovered when the roots' signature moves, sent with each session's
//! state laid over its row (its host's, else core's verdict on the poller's last probe), and only when what the windows
//! would see changed (a `LoadSessions` always answers).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use ccm_domain::backend::SessionActivity;
use ccm_domain::{Event, SessionId, SessionRow};

use crate::persist::Outside;
use crate::util::lock;

use super::automations::Links;
use super::client::Shared;

#[derive(Default)]
pub(super) struct Catalog {
    listing: Mutex<Listing>,
}

#[derive(Default)]
struct Listing {
    /// The roots' signature the rows were discovered at.
    signature: Option<u64>,
    /// Discovery's rows, every one idle.
    rows: Vec<SessionRow>,
    warnings: Vec<String>,
    /// Every tool the sessions called, most used first.
    tools: Vec<(String, u64)>,
    parent_stamp: Option<(SystemTime, u64, u64)>,
    parents: BTreeMap<String, SessionId>,
    /// The automations' sessions as last marked on the rows.
    links: Arc<Links>,
    sent_rows: Option<Vec<SessionRow>>,
    sent_warnings: Option<Vec<String>>,
    sent_tools: Option<Vec<(String, u64)>>,
}

impl Listing {
    fn refresh_parents(&mut self, store: &crate::persist::ParentsStore, answer: bool) -> std::io::Result<bool> {
        let stamp = store.stamp()?;
        if !answer && stamp == self.parent_stamp {
            return Ok(false);
        }
        self.parents = store.load()?.into_iter().filter_map(|(id, parent)| Some((id, SessionId::new(parent).ok()?))).collect();
        self.parent_stamp = stamp;
        Ok(true)
    }

    fn overlay(&mut self) {
        for row in &mut self.rows {
            row.spawned_by = self.parents.get(row.id.as_str()).cloned();
        }
        self.links.mark(&mut self.rows);
    }
}

impl Shared {
    /// Re-discovers when `answer` asks (a `LoadSessions`) or the roots changed, then sends `Sessions`, `Warnings` and
    /// `Tools`: always when answering, else only what changed. One lock covers them all, so two passes never send out of
    /// order.
    pub(super) fn refresh(&self, answer: bool) {
        let mut listing = lock(&self.catalog.listing);
        let signature = self.store.signature();
        let rediscover = answer || listing.signature != Some(signature);
        if rediscover {
            match self.store.discover() {
                Ok(found) => {
                    self.hosts.learn(&found.rows);
                    listing.signature = Some(signature);
                    listing.rows = found.rows;
                    listing.warnings = found.warnings;
                    listing.tools = found.tools.into_iter().map(|(name, n)| (name, u64::try_from(n).unwrap_or(u64::MAX))).collect();
                }
                Err(error) if answer => return self.failed("load sessions", error),
                Err(error) => eprintln!("ccm-core: discovering sessions: {error}"),
            }
        }
        let changed = listing.refresh_parents(&self.parents, answer).unwrap_or_else(|error| {
            eprintln!("ccm-core: loading spawn parents: {error}");
            false
        });
        let links = self.sync_automations();
        let relinked = *listing.links != *links;
        listing.links = links;
        if changed || relinked || rediscover {
            listing.overlay();
        }
        let activity = self.hosts.activity();
        let outside = self.outside(&mut lock(&self.status));
        let rows = overlaid(&listing.rows, &activity, &outside, self.now_ms());
        let mut events = Vec::new();
        if answer || listing.sent_rows.as_ref() != Some(&rows) {
            events.push(Event::Sessions(rows.clone()));
            listing.sent_rows = Some(rows);
        }
        if answer || listing.sent_warnings.as_ref() != Some(&listing.warnings) {
            events.push(Event::Warnings(listing.warnings.clone()));
            listing.sent_warnings = Some(listing.warnings.clone());
        }
        if answer || listing.sent_tools.as_ref() != Some(&listing.tools) {
            events.push(Event::Tools { tools: listing.tools.clone() });
            listing.sent_tools = Some(listing.tools.clone());
        }
        if !events.is_empty() {
            self.broadcast.push(events);
        }
    }

    /// Discovery's rows as last found.
    pub(super) fn rows(&self) -> Vec<SessionRow> {
        lock(&self.catalog.listing).rows.clone()
    }

    /// `rows` with each session's state laid over it, as the windows see them.
    pub(super) fn shown_rows(&self) -> Vec<SessionRow> {
        let outside = self.outside(&mut lock(&self.status));
        overlaid(&self.rows(), &self.hosts.activity(), &outside, self.now_ms())
    }

    /// `session`'s row as discovery last listed it.
    pub(super) fn listed(&self, session: &SessionId) -> Option<SessionRow> {
        lock(&self.catalog.listing).rows.iter().find(|r| &r.id == session).cloned()
    }

    /// `session`'s row, discovering again first when the roots changed since (a file written a moment ago).
    pub(super) fn row(&self, session: &SessionId) -> Option<SessionRow> {
        self.listed(session).or_else(|| {
            self.refresh(false);
            self.listed(session)
        })
    }
}

/// `rows` with each session's state: its host's, else what `outside` says at `now_ms`.
fn overlaid(rows: &[SessionRow], activity: &[SessionActivity], outside: &Outside, now_ms: i64) -> Vec<SessionRow> {
    rows.iter()
        .map(|row| {
            let state = activity.iter().find(|a| a.session == row.id).map_or_else(|| outside.state(row, now_ms), |host| host.state);
            SessionRow { state, ..row.clone() }
        })
        .collect()
}
