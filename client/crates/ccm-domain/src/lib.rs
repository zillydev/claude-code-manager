//! Claude Code Manager's pure domain: session DTOs, the backend's command and event contract, the four state machines
//! (host & turn lifecycle, queue/steer/interrupt, the request lock, focus/escape/window routing) and the pure rules the
//! views share (appearance modes, find, naming, marks, lineage, `claude-code-manager://` deep links). No I/O, no async
//! and no UI framework, so every rule here is tested in-process with unit tests and proptest invariants.

#![deny(clippy::unwrap_used, clippy::expect_used)]

pub mod appearance;
pub mod backend;
pub mod deep_link;
pub mod find;
pub mod lineage;
pub mod machines;
pub mod marks;
pub mod naming;
pub mod session;
pub mod window;

pub use backend::{Command, Event};
pub use deep_link::{DeepLink, DeepLinkError};
pub use session::{InvalidSessionId, LineageRefs, Provider, SessionId, SessionRow, SessionState};
pub use window::{BlockReason, CloseDecision, WindowKey, WindowKeys, close_decision};
