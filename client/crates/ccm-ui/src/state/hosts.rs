//! The Open tab: every CLI the app runs, from `Event::Activity`, this window's first, running first and
//! then by last turn. A host's card opens its session here, or shows it in its home window (the one that last sent to
//! or answered it) and brings that window forward; attached workers' hosts fold into their owner's card; its ✕ ends the host, and Close idle ends only the idle ones.

use std::collections::BTreeMap;

use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::chat::{ChatCommand, HostPhase};
use ccm_domain::{BlockReason, SessionId, SessionState, WindowKey};

use super::State;
use super::guard::Closing;
use super::shared::WindowEvent;
use crate::list::filter::last_turn_ms;

/// Whether `host` has a CLI starting, running or being ended.
pub fn is_live(host: &SessionActivity) -> bool {
    matches!(host.phase, HostPhase::Starting | HostPhase::Live | HostPhase::Closing)
}

/// The hosts Close idle ends: live and idle, never one running a turn or waiting for an answer.
pub fn idle_hosts(hosts: &[SessionActivity]) -> Vec<SessionId> {
    hosts.iter().filter(|h| h.phase == HostPhase::Live && h.state == SessionState::Idle).map(|h| h.session.clone()).collect()
}

/// The most the Open tab's badge counts before it says "99+".
const BADGE_MAX: usize = 99;

/// A card of the Open tab: a top-level session with its own CLI, its attached workers' or both.
pub struct OpenHost<'a> {
    /// The row's id, a deleted parent's when only its workers are left.
    pub session: SessionId,
    pub host: Option<&'a SessionActivity>,
    /// Its attached workers' CLIs.
    pub workers: Vec<&'a SessionActivity>,
    /// The home window, parsed; `None` until this window hears of the open window it names.
    pub home: Option<WindowKey>,
    /// Whether this window is its home.
    pub here: bool,
    pub machine: ccm_domain::MachineId,
}

impl OpenHost<'_> {
    /// How many of its workers' CLIs run a turn.
    pub fn workers_running(&self) -> usize {
        self.workers.iter().filter(|h| h.state == SessionState::Running).count()
    }

    fn all(&self) -> impl Iterator<Item = &SessionActivity> {
        self.host.into_iter().chain(self.workers.iter().copied())
    }
}

impl State {
    /// A card for each session with a live host of its own or an attached worker's, on every machine that answers, This
    /// Mac's first: this window's first, then the other windows' oldest window first, then any homed in no open window;
    /// within each window, the ones running a turn first, then the most recent turn first.
    pub fn open_hosts(&self) -> Vec<OpenHost<'_>> {
        let machines = self.data.order();
        let open = self.shared.session_window_keys();
        let home = |h: &SessionActivity| h.window.as_deref().and_then(WindowKey::parse).filter(|k| open.contains(k));
        let rank = |k: &Option<WindowKey>| match k {
            Some(k) if *k == self.key => 0,
            Some(k) => 1 + open.iter().position(|o| o == k).unwrap_or(open.len()),
            None => 1 + open.len(),
        };
        let last_turn = |h: &SessionActivity| self.data.row(&h.session).map_or(i64::MIN, last_turn_ms);
        let mut cards: BTreeMap<SessionId, OpenHost<'_>> = BTreeMap::new();
        for host in self.data.activity.iter().filter(|h| is_live(h)) {
            let machine = self.data.machine_of(&host.session);
            if self.offline(&machine) {
                continue;
            }
            let session = self.row_for(&host.session);
            let card = cards.entry(session.clone()).or_insert_with(|| OpenHost {
                session,
                host: None,
                workers: Vec::new(),
                home: None,
                here: false,
                machine,
            });
            if card.session == host.session {
                card.home = home(host);
                card.here = card.home.as_ref() == Some(&self.key);
                card.host = Some(host);
            } else {
                card.workers.push(host);
            }
        }
        let mut cards: Vec<OpenHost<'_>> = cards.into_values().collect();
        let machine = |o: &OpenHost<'_>| machines.iter().position(|m| *m == o.machine).unwrap_or(machines.len());
        cards.sort_by_cached_key(|o| {
            let working = o.all().any(|h| matches!(h.state, SessionState::Running | SessionState::Background));
            (machine(o), rank(&o.home), !working, std::cmp::Reverse(o.all().map(last_turn).max()))
        });
        cards
    }

    /// The Open tab's badge: how many sessions it lists ("99+" past 99) and whether one, or a worker under it, is
    /// mid-turn; `None` for none.
    pub fn open_badge(&self) -> Option<(String, bool)> {
        let cards = self.open_hosts();
        let working = cards.iter().any(|o| o.all().any(|h| h.state == SessionState::Running));
        match cards.len() {
            0 => None,
            n if n > BADGE_MAX => Some((format!("{BADGE_MAX}+"), working)),
            n => Some((n.to_string(), working)),
        }
    }

    /// Shows `session` in its host's home window and brings that window forward; here when this window is its home or
    /// the home is gone.
    pub fn switch_to(&mut self, session: &SessionId, home: Option<&WindowKey>) {
        match home.filter(|k| **k != self.key && self.shared.session_window_keys().contains(k)) {
            Some(home) => {
                self.shared.deliver(home, WindowEvent::Show { session: session.clone() });
                self.focus_window(home);
            }
            None => self.select(session),
        }
    }

    /// A press on the card `row`: its session where it lives, or a deleted parent's newest worker here.
    pub fn open_card(&mut self, row: &SessionId, home: Option<&WindowKey>) {
        self.switch_to(&self.opened_by(row), home);
    }

    /// The Open tab's ✕: an idle host ends now, unless it is at work by the time that arrives; a busy one asks first,
    /// since ending it loses the turn.
    pub fn close_host(&mut self, session: &SessionId) {
        let Some(host) = self.data.activity_of(session) else { return };
        match host.state {
            SessionState::Idle => self.close_host_now(session.clone(), ChatCommand::CloseIdle),
            SessionState::Running | SessionState::Background => self.ask_host(session, true),
            SessionState::AwaitingInput => self.ask_host(session, false),
        }
    }

    fn ask_host(&mut self, session: &SessionId, running: bool) {
        let (busy, waiting) = if running { (vec![session.clone()], Vec::new()) } else { (Vec::new(), vec![session.clone()]) };
        self.ask(Closing::Host(session.clone()), BlockReason { running: busy, awaiting_input: waiting });
    }

    /// What Close idle ends: every idle host in the app but an attached worker's while a session above it is up, since that
    /// one may prompt it again.
    pub fn closable_hosts(&self) -> Vec<SessionId> {
        let up = |id: &SessionId| self.data.activity_of(id).is_some_and(is_live) || self.data.row(id).is_some_and(|r| r.state.is_busy());
        let mut idle = idle_hosts(&self.data.activity);
        idle.retain(|id| !self.workers.graph().breadcrumb(id).iter().any(|above| above != id && up(above)));
        idle
    }

    /// Close idle. Each host checks again as the command arrives, since what this window last drew may be behind.
    pub fn close_idle(&mut self) {
        for session in self.closable_hosts() {
            self.close_host_now(session, ChatCommand::CloseIdle);
        }
    }
}

#[cfg(test)]
mod tests;
