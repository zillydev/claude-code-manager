//! The Open tab: every Claude and Agy CLI the app runs, from `Event::Activity`, this window's first, running first and
//! then by last turn. A host's card opens its session here, or shows it in its home window (the one that last sent to
//! or answered it) and brings that window forward; its ✕ ends the host, and Close idle ends only the idle ones.

use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::chat::HostPhase;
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

/// A host as the Open tab lists it.
pub struct OpenHost<'a> {
    pub host: &'a SessionActivity,
    /// The home window, parsed; `None` until this window hears of the open window it names.
    pub home: Option<WindowKey>,
    /// Whether this window is its home.
    pub here: bool,
    pub machine: ccm_domain::MachineId,
}

impl State {
    /// The live hosts of every machine that answers, This Mac's first: this window's first, then the other windows'
    /// oldest window first, then any homed in no open window; within each window, the ones running a turn first, then
    /// the most recent turn first.
    pub fn open_hosts(&self) -> Vec<OpenHost<'_>> {
        let machines = self.data.order();
        let open = self.shared.open_keys();
        let home = |h: &SessionActivity| h.window.as_deref().and_then(WindowKey::parse).filter(|k| open.contains(k));
        let rank = |k: &Option<WindowKey>| match k {
            Some(k) if *k == self.key => 0,
            Some(k) => 1 + open.iter().position(|o| o == k).unwrap_or(open.len()),
            None => 1 + open.len(),
        };
        let last_turn = |h: &SessionActivity| self.data.row(&h.session).map_or(i64::MIN, last_turn_ms);
        let mut live: Vec<OpenHost<'_>> = self
            .data
            .activity
            .iter()
            .filter(|h| is_live(h))
            .map(|host| {
                let home = home(host);
                OpenHost { here: home.as_ref() == Some(&self.key), home, host, machine: self.data.machine_of(&host.session) }
            })
            .filter(|o| !self.offline(&o.machine))
            .collect();
        let machine = |o: &OpenHost<'_>| machines.iter().position(|m| *m == o.machine).unwrap_or(machines.len());
        live.sort_by_key(|o| {
            (
                machine(o),
                rank(&o.home),
                !matches!(o.host.state, SessionState::Running | SessionState::Background),
                std::cmp::Reverse(last_turn(o.host)),
            )
        });
        live
    }

    /// The Open tab's badge: how many CLIs the app runs ("99+" past 99) and whether any is mid-turn; `None` for none.
    pub fn open_badge(&self) -> Option<(String, bool)> {
        let reachable = |h: &&SessionActivity| !self.offline(&self.data.machine_of(&h.session));
        let live: Vec<&SessionActivity> = self.data.activity.iter().filter(|h| is_live(h)).filter(reachable).collect();
        let working = live.iter().any(|h| h.state == SessionState::Running);
        match live.len() {
            0 => None,
            n if n > BADGE_MAX => Some((format!("{BADGE_MAX}+"), working)),
            n => Some((n.to_string(), working)),
        }
    }

    /// Shows `session` in its host's home window and brings that window forward; here when this window is its home or
    /// the home is gone.
    pub fn switch_to(&mut self, session: &SessionId, home: Option<&WindowKey>) {
        match home.filter(|k| **k != self.key && self.shared.open_keys().contains(k)) {
            Some(home) => {
                self.shared.deliver(home, WindowEvent::Show { session: session.clone() });
                self.focus_window(home);
            }
            None => self.select(session),
        }
    }

    /// The Open tab's ✕: an idle host ends now; a busy one asks first, since ending it loses the turn.
    pub fn close_host(&mut self, session: &SessionId) {
        let Some(host) = self.data.activity_of(session) else { return };
        match host.state {
            SessionState::Idle => self.close_host_now(session.clone(), false),
            SessionState::Running | SessionState::Background => self.ask_host(session, true),
            SessionState::AwaitingInput => self.ask_host(session, false),
        }
    }

    fn ask_host(&mut self, session: &SessionId, running: bool) {
        let (busy, waiting) = if running { (vec![session.clone()], Vec::new()) } else { (Vec::new(), vec![session.clone()]) };
        self.ask(Closing::Host(session.clone()), BlockReason { running: busy, awaiting_input: waiting });
    }

    /// Close idle: ends every idle host in the app.
    pub fn close_idle(&mut self) {
        for session in idle_hosts(&self.data.activity) {
            self.close_host_now(session, false);
        }
    }
}

#[cfg(test)]
mod tests;
