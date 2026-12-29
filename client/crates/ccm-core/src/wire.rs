//! A CLI's or service's protocol with no process, socket, thread or clock: what was heard and the host's inputs in,
//! events and what to say out. `wire_driver` runs one over a transport.

use std::time::Duration;

use ccm_domain::backend::chat::{ChatEvent, PromptId};

use crate::driver::{DriverError, DriverInput, TitleAsk, Titled};
use crate::timing;

/// What one thing heard, one input or one tick produced.
#[derive(Debug, PartialEq)]
pub struct Output<S = String> {
    pub events: Vec<ChatEvent>,
    /// What the transport sends, in order.
    pub lines: Vec<S>,
    /// The session could not be opened: the transport ends.
    pub fail_start: bool,
    /// A title to ask Claude for, off the driver's threads; `Wire::titled` hears what it came to.
    pub title: Option<TitleAsk>,
}

/// By hand: the derive would ask for `S: Default`.
impl<S> Default for Output<S> {
    fn default() -> Self {
        Output { events: Vec::new(), lines: Vec::new(), fail_start: false, title: None }
    }
}

impl<S> Output<S> {
    pub fn merge(&mut self, more: Output<S>) {
        self.events.extend(more.events);
        self.lines.extend(more.lines);
        self.fail_start |= more.fail_start;
        self.title = more.title.or(self.title.take());
    }
}

pub trait Wire: Send + 'static {
    /// What the transport sends: a stdin line, or a service's call.
    type Say: Send + 'static;
    /// What the transport heard: a stdout line, or a service's event or answer.
    type Heard: ?Sized;

    /// The first things said, as the transport starts.
    fn start(&mut self) -> Output<Self::Say>;
    fn hear(&mut self, heard: &Self::Heard, now_ms: i64) -> Output<Self::Say>;
    fn input(&mut self, input: DriverInput, now_ms: i64) -> Result<Output<Self::Say>, DriverError>;
    /// `ChatDriver::wake`.
    fn wake(&mut self) -> Output<Self::Say> {
        Output::default()
    }
    /// The session is open and takes prompts.
    fn live(&self) -> bool;
    /// A turn is running or parked on a card.
    fn in_turn(&self) -> bool;
    /// What the peer must hear before the host ends the transport (Codex's queued rows, which outlive its process).
    fn closing(&mut self) -> Output<Self::Say> {
        Output::default()
    }
    /// Whether the peer answered everything `closing` said.
    fn closed_clean(&self) -> bool {
        true
    }
    /// How long a close waits for `closed_clean`.
    fn close_flush(&self) -> Duration {
        timing::CLOSE_FLUSH
    }
    /// `ChatDriver::returned_unsettled`.
    fn returned_unsettled(&self) -> Vec<PromptId> {
        Vec::new()
    }
    /// What the title `Output::title` asked for came to, heard only while the transport runs and the host has not closed.
    fn titled(&mut self, titled: Titled, now_ms: i64) -> Output<Self::Say> {
        drop((titled, now_ms));
        Output::default()
    }
    /// When `tick` is due, in epoch milliseconds.
    fn due(&self) -> Option<i64> {
        None
    }
    /// Moves `due` on, or is called again at once.
    fn tick(&mut self, _now_ms: i64) -> Output<Self::Say> {
        Output::default()
    }
}
