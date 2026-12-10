//! The close guard: ⌘W or the close button, ⌘Q, and the Open tab's ✕ on a busy host ask the backend whether the
//! close may go ahead. Blocked, the window draws a dialog naming what is running or waits for an answer, and its
//! "anyway" button closes, quits or ends the host without asking again.

use ccm_domain::backend::ChatCommand;
use ccm_domain::{BlockReason, CloseDecision, Command, SessionId};
use rune::Tx;

use super::State;
use super::overlays::Surface;
use super::shared::WindowEvent;

/// What the dialog would end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Closing {
    Window,
    App,
    /// One host, from the Open tab.
    Host(SessionId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guard {
    pub closing: Closing,
    pub reason: BlockReason,
}

impl State {
    /// ⌘W and the close button: true when this window may close now (always while another stays open); otherwise the
    /// dialog asks.
    pub fn may_close(&mut self) -> bool {
        match self.shared.backend().guard(Some(&self.key.to_string())) {
            CloseDecision::Allow => true,
            CloseDecision::Block(reason) => {
                self.ask(Closing::Window, reason);
                false
            }
        }
    }

    /// ⌘Q: true when the app may quit now; otherwise the window focused last (this one when none was) asks.
    pub fn may_quit(&mut self) -> bool {
        let CloseDecision::Block(reason) = self.shared.backend().guard(None) else { return true };
        match self.shared.last_focused().filter(|k| *k != self.key) {
            Some(other) => {
                self.shared.deliver(&other, WindowEvent::AskQuit(reason));
                self.shared.focus(&other);
            }
            None => self.ask(Closing::App, reason),
        }
        false
    }

    /// Shows the dialog for `closing`, replacing any it showed.
    pub(super) fn ask(&mut self, closing: Closing, reason: BlockReason) {
        self.overlays.close_where(|s| matches!(s, Surface::Guard(_)));
        self.overlays.open(Surface::Guard(Guard { closing, reason }));
    }

    /// The dialog on top, if one shows.
    pub fn guard(&self) -> Option<&Guard> {
        self.overlays.layers().iter().rev().find_map(|l| match &l.surface {
            Surface::Guard(g) => Some(g),
            _ => None,
        })
    }

    /// "Close anyway" / "Quit anyway": a closing window or app skips its guard, and a host closes even mid-question.
    pub fn confirm_guard(&mut self, tx: &mut Tx) {
        let Some(guard) = self.guard().cloned() else { return };
        self.cancel_guard();
        match guard.closing {
            Closing::Window => tx.close_window(),
            Closing::App => tx.quit(),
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
