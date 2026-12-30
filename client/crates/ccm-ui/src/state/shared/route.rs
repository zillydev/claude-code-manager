//! Where an event addressed to one window goes: a link, a transcript view's events, a global find's answer.

use ccm_core::Event;
use ccm_domain::backend::automations::LogChunk;
use ccm_domain::backend::{FindPage, Transcript, TranscriptDelta};
use ccm_domain::{BlockReason, MachineId, SessionId, WindowKey};

use super::Registry;
use crate::state::Leaving;
use crate::state::chat::lazy::LazyTarget;

/// An event for one window.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowEvent {
    SpawnWindow {
        spawn: Box<crate::windows::WindowSpawn>,
        then: Option<Box<WindowEvent>>,
    },
    TodoResult {
        ask: u64,
        outcome: ccm_domain::backend::TodoOutcome,
    },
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
    /// Only the elected window displays the app prompt.
    AskQuit(BlockReason, Vec<String>),
    /// This window's drafts hold up a quit or an update restart.
    ResolveDrafts(Leaving),
    /// No window holds a draft any more, so the restart this window asked for goes on.
    RestartForUpdate,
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
    pub(super) fn route(&mut self, machine: &MachineId, event: Event) -> Option<(WindowKey, WindowEvent)> {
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
                let named = window.as_deref().and_then(WindowKey::parse);
                return self.external(named, WindowEvent::OpenSession { session, new_window: window.is_none() });
            }
            Event::LinkRefused { url, reason } => return self.external(None, WindowEvent::LinkRefused { url, reason }),
            Event::TodoResult { ask, outcome } => return self.todo_result(ask, outcome),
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
