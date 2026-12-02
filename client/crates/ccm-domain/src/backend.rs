//! What the UI asks of a backend and what it hears back: plain data, so the same shapes serve the
//! real store, the in-memory fake and any later transport.

use crate::session::SessionRow;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Read every session from the store, answered by `Event::Sessions` or `Event::Failed`.
    LoadSessions,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The whole session list, most recently changed first.
    Sessions(Vec<SessionRow>),
    /// A command failed; the text says what and why.
    Failed(String),
}
