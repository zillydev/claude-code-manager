//! Quit captures a fixed set of local hosts. The Open tab can also end a single busy host.

use ccm_domain::backend::ChatCommand;
use ccm_domain::{BlockReason, CloseDecision, Command, SessionId};
use rune::Tx;

use super::State;
use super::overlays::Surface;
use super::shared::WindowEvent;

/// What the dialog would end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Closing {
    App(Vec<String>),
    /// One host, from the Open tab.
    Host(SessionId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guard {
    pub closing: Closing,
    pub reason: BlockReason,
    pub stop_failed: bool,
}

impl crate::WindowShell {
    /// Rune stops at the first deferral, so all windows elect one prompt owner.
    pub fn may_quit(&mut self, remotes: &[String]) -> bool {
        let CloseDecision::Block(reason) = self.shared.backend().guard(None) else { return true };
        match self.shared.claim_quit_guard().filter(|k| *k != self.key) {
            Some(other) => {
                self.shared.deliver(&other, WindowEvent::AskQuit(reason, remotes.to_vec()));
                self.shared.focus(&other);
            }
            None => self.dispatch(WindowEvent::AskQuit(reason, remotes.to_vec())),
        }
        false
    }

    pub fn guard(&self) -> Option<&Guard> {
        self.guard.as_ref()
    }
    pub fn cancel_guard(&mut self) {
        if self.guard.take().is_some() {
            self.shared.release_quit_guard(&self.key);
        }
    }

    pub fn confirm_guard(&mut self, tx: &mut Tx) {
        if self.guard.is_some() {
            self.cancel_guard();
            tx.quit();
        }
    }
    pub fn stop_and_quit(&mut self, tx: &mut Tx) {
        let Some(mut guard) = self.guard().filter(|g| matches!(g.closing, Closing::App(_))).cloned() else { return };
        let reason = &guard.reason;
        let sessions: Vec<_> = reason.running.iter().chain(&reason.awaiting_input).cloned().collect();
        if let Err(error) = self.shared.backend().stop_sessions(&sessions) {
            eprintln!("ccm-ui: stopping local sessions: {error}");
            guard.stop_failed = true;
            self.guard = Some(guard);
            return;
        }
        self.confirm_guard(tx);
    }
}

impl State {
    /// Shows the dialog for `closing`, replacing any it showed.
    pub(super) fn ask(&mut self, closing: Closing, reason: BlockReason) {
        self.overlays.close_where(|s| matches!(s, Surface::Guard(_)));
        self.overlays.open(Surface::Guard(Guard { closing, reason, stop_failed: false }));
    }

    /// The dialog on top, if one shows.
    pub fn guard(&self) -> Option<&Guard> {
        self.overlays.layers().iter().rev().find_map(|l| match &l.surface {
            Surface::Guard(g) => Some(g),
            _ => None,
        })
    }

    pub fn confirm_guard(&mut self, tx: &mut Tx) {
        let Some(guard) = self.guard().cloned() else { return };
        self.cancel_guard();
        match guard.closing {
            Closing::App(_) => tx.quit(),
            Closing::Host(session) => self.close_host_now(session, true),
        }
    }

    pub fn cancel_guard(&mut self) {
        self.overlays.close_where(|s| matches!(s, Surface::Guard(_)));
    }

    /// Ends `session`'s host; without `force` the host refuses while it waits for an answer.
    pub(super) fn close_host_now(&mut self, session: SessionId, force: bool) {
        let command = ChatCommand::Close { force };
        self.shared.send(Command::Chat { session, window: self.key.to_string(), command });
    }
}
