//! Claude Code Manager's pure domain: session DTOs, the backend's command and event contract, the four state machines
//! (host & turn lifecycle, queue/steer/interrupt, the request lock, focus/escape/window routing) and the pure rules the
//! views share (terminal output, appearance modes, find, naming, marks, jumps, row keys, the Details figures, lineage,
//! `claude-code-manager://` deep links). No I/O, no async and no UI framework, so every rule here is tested in-process
//! with unit tests and proptest invariants.

#![deny(clippy::unwrap_used, clippy::expect_used)]

pub mod ansi;
pub mod appearance;
pub mod archive;
pub mod backend;
pub mod deep_link;
pub mod details;
pub mod find;
pub mod jump;
pub mod lineage;
pub mod machines;
pub mod marks;
pub mod naming;
pub mod pick;
pub mod rows;
pub mod session;
pub mod usage;
pub mod window;
pub mod workers;

pub use backend::machine::*;
pub use backend::{Command, Event};
pub use deep_link::{DeepLink, DeepLinkError};
pub use pick::{Folder, Places, ProjectPick};
pub use session::{InvalidSessionId, LineageRefs, Provider, SessionId, SessionRow, SessionState};
pub use window::{BlockReason, CloseDecision, WindowKey, WindowKeys, close_decision};
