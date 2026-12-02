//! Claude Code Manager's pure domain: session DTOs, the backend's command and event shapes, the
//! multi-window router's keys and close decision, and `ccm://` deep links. No I/O, no async and no
//! UI framework, so every rule here is tested in-process with unit tests and proptest invariants.

#![deny(clippy::unwrap_used, clippy::expect_used)]

pub mod backend;
pub mod deep_link;
pub mod session;
pub mod window;

pub use backend::{Command, Event};
pub use deep_link::{DeepLink, DeepLinkError};
pub use session::{InvalidSessionId, SessionId, SessionRow, SessionState};
pub use window::{BlockReason, CloseDecision, WindowKey, WindowKeys, close_decision};
