//! The `ccm session` orchestrator: one daemon per user hosts Claude Code, Antigravity CLI and Codex CLI sessions through
//! ccm-core's `Hosts`, so any agent or person can spawn, wait on, answer, steer, stop and close them from a shell.

#![deny(clippy::unwrap_used, clippy::expect_used)]

pub mod client;
pub mod clock;
pub mod config;
pub mod daemon;
pub mod journal;
pub mod lock;
pub mod machine;
pub mod protocol;

pub use config::OrchConfig;

/// The provider type the CLI parses `--provider` into, so the CLI needs no edge of its own into client/.
pub use ccm_domain::session::Provider;
