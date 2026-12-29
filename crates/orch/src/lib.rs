//! The `ccm session` orchestrator: one daemon per user hosts Claude Code, Antigravity CLI, Codex CLI and OpenCode
//! sessions through ccm-core's `Hosts`, so any agent or person can spawn, wait on, answer, steer, stop and close them
//! from a shell.

pub mod client;
pub mod clock;
pub mod config;
pub mod daemon;
pub mod journal;
pub mod lock;
pub mod machine;
pub mod machines;
pub mod protocol;
pub mod scheduler;
pub mod service;

/// What OpenCode's running service says of the guard in the workspaces it has open.
pub use ccm_core::opencode::unguarded;
pub use ccm_core::run::serve as serve_run;
pub use ccm_core::shim::serve as serve_shim;
pub use ccm_core::store::provider;
pub use config::OrchConfig;

/// The provider type the CLI parses `--provider` into, so the CLI needs no edge of its own into client/.
pub use ccm_domain::session::Provider;
