//! Claude Code Manager's backend, `RealBackend`: `Command`s in, `Event`s out. It serves the user's sessions
//! (`store`), their own data (`persist`) and live CLIs (`hosts`); tests point it at fixture folders and recorded CLIs.

#![deny(clippy::unwrap_used, clippy::expect_used)]

pub mod agy;
pub mod backend;
pub use backend::Backend;
pub mod claude;
pub mod codex;
pub mod driver;
pub mod hosts;
pub mod http;
pub mod line_driver;
mod login_shell;
pub mod multi;
pub use multi::MultiBackend;
pub mod opencode;
mod outbox;
pub mod persist;
pub mod power;
pub mod process;
pub mod real;
pub mod rpc;
pub mod run;
pub mod service_driver;
pub mod session_lock;
pub mod shim;
pub mod shots;
pub mod store;
#[cfg(feature = "testkit")]
pub mod testkit;
pub mod timing;
pub mod transport;
mod usage;
mod util;
pub mod wire;
pub mod wire_driver;

use std::path::PathBuf;
use std::sync::Arc;

pub use ccm_domain::{Command, Event};
pub use real::RealBackend;

/// Called from any thread once events are queued; the UI passes its event loop's wake.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Where a backend keeps the user's own files, for Settings to name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataPaths {
    /// `config.json`, `session-meta.json` and the rest.
    pub config_dir: PathBuf,
    /// The session status file Settings → Integrations publishes.
    pub status_file: PathBuf,
}
