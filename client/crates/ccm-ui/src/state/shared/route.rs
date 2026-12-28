//! Where an event addressed to one window goes: a link, a transcript view's events, a global find's answer.

use ccm_core::Event;
use ccm_domain::backend::automations::LogChunk;
use ccm_domain::backend::{FindPage, Transcript, TranscriptDelta};
use ccm_domain::{BlockReason, MachineId, SessionId, WindowKey};

use super::Registry;
use crate::state::chat::lazy::LazyTarget;

/// An event for one window.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowEvent {
    /// A link to show `session`: here, or in a window this one opens when the router named none.
    OpenSession {
        session: SessionId,
        new_window: bool,
    },
    LinkRefused {
        url: String,
        reason: String,
    },
    /// Another window's Open tab switched here to show `session`.
    Show {
        session: SessionId,
    },
    /// A quit another window was asked for is blocked: this window, focused last, asks about it.
    AskQuit(BlockReason, Vec<String>),
    Transcript {
        view: u64,
        transcript: Box<Transcript>,
    },
    TranscriptDelta {
        view: u64,
        delta: TranscriptDelta,
    },
    TranscriptFailed {
        view: u64,
    },
    /// The next of the output this window follows.
    AutomationLog(LogChunk),
    /// A page of this window's global find.
    FindResults(FindPage),
    /// The workspace of a first send no window shows could not be made.
    FirstSendFailed {
        target: LazyTarget,
        error: String,
    },
    /// This window's global find had errors and never ran.
    FindRefused(Vec<String>),
}

impl Registry {
    /// A link goes to the window the router named, or to the oldest open window (which opens a new one when none was
    /// named); a refused link to the window focused last; a transcript event to the window that opened its view; a find's
    /// answer to the window that asked (a refusal names no query, so it answers the oldest find). A remote `machine`
    /// reaches only the views that read its own sessions.
    pub(super) fn route(&mut self, machine: &MachineId, event: Event, oldest: Option<&WindowKey>) -> Option<(WindowKey, WindowEvent)> {
        let admitted = match &event {
            Event::Transcript { view, .. } | Event::TranscriptDelta { view, .. } | Event::TranscriptFailed { view, .. } => {
                self.view_machines.get(view) == Some(machine)
            }
            _ => *machine == MachineId::Local,
        };
        if !admitted {
            return None;
        }
        let (to, event) = match event {
            Event::OpenSession { window, session } => {
                let named = window.as_deref().and_then(WindowKey::parse).filter(|k| self.windows.contains_key(k));
                let new_window = window.is_none();
                (named.or_else(|| oldest.cloned()), WindowEvent::OpenSession { session, new_window })
            }
            Event::LinkRefused { url, reason } => {
                (self.last_focused.clone().or_else(|| oldest.cloned()), WindowEvent::LinkRefused { url, reason })
            }
            Event::Transcript { view, transcript } => {
                (self.views.get(&view).cloned(), WindowEvent::Transcript { view, transcript: Box::new(transcript) })
            }
            Event::TranscriptDelta { view, delta } => (self.views.get(&view).cloned(), WindowEvent::TranscriptDelta { view, delta }),
            Event::TranscriptFailed { view, .. } => (self.views.get(&view).cloned(), WindowEvent::TranscriptFailed { view }),
            Event::AutomationLog(chunk) => (self.views.get(&chunk.view).cloned(), WindowEvent::AutomationLog(chunk)),
            Event::FindResults(page) => {
                let at = self.finds.iter().position(|(_, query, p)| *query == page.query && *p == page.page)?;
                (Some(self.finds.remove(at).0), WindowEvent::FindResults(page))
            }
            Event::FindRefused { errors } => {
                let asked = (!self.finds.is_empty()).then(|| self.finds.remove(0).0);
                (asked, WindowEvent::FindRefused(errors))
            }
            _ => return None,
        };
        Some((to?, event))
    }
}
