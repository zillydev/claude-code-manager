//! `AgyDriver`: Antigravity CLI over `agy acp --disable-telemetry`, ACP's JSON-RPC 2.0 on stdio, as
//! `kb/agents/agy-acp-protocol.md` and the recordings in `tests/fixtures/agy-wire/` (agy 1.5.22) describe it.
//!
//! - `rpc`: line framing (requests both ways, notifications, replies in any order, error objects).
//! - `translate`: the sans-IO translator, wire lines in, `ChatEvent`s and reply lines out.
//! - `steps`: the read-only reader of the `conversations/<id>.db` rows agy adds.
//! - `reconcile`: `Reconciled`, which wraps the wire driver and reads those rows as agy writes them to name prompts and
//!   settle blocks, and at a turn's end to tell a failed turn apart (agy reports upstream API errors as `end_turn`).
//! - `driver`: the process shell over `process::ChildGroup` and its `DriverFactory`, which starts it reconciled.
//! - `probe`: `agy models`, which lists the models before any session of agy runs.

mod driver;
mod probe;
mod reconcile;
pub mod rpc;
pub mod steps;
mod tasks;
pub mod translate;
mod usage;

pub use driver::{AgyDriver, AgyDriverFactory};
pub use probe::{parse_models, probe};
pub use reconcile::Reconciled;
pub use translate::{Output, Translator};
pub use usage::{parse as parse_usage, usage};

/// The arguments the driver adds after `DriverSpec::program_args`.
pub const ACP_ARGS: [&str; 2] = ["acp", "--disable-telemetry"];

/// The first agy that steers a running turn with a second `session/prompt` instead of queueing it.
pub const STEER_SINCE: (u32, u32, u32) = (1, 5, 0);

/// Why a listed session whose `conversations/<id>.db` went (deleted since it was listed) takes no prompt: a fresh
/// `session/new` would carry it on under a new id, unrelated to it.
pub const GONE: &str = "This Antigravity session was deleted; it can't be continued here.";

/// Session modes `session/set_mode` must never be sent, even when advertised: agy rejects them, and they would bypass
/// the user's permission policy.
pub const FORBIDDEN_MODES: [&str; 2] = ["yolo", "auto_edit"];

/// The variables `agy` must never inherit: a Claude bypass flag would leak into the tools agy runs.
pub const ENV_REMOVE: [&str; 1] = [crate::claude::SKIP_PERMISSIONS_ENV];

/// Forces agy to read and write its OAuth token file instead of invoking `/usr/bin/security`, which pops up a macOS
/// "Keychain Not Found" dialog when agy runs under a sandbox `HOME` without a login keychain.
pub const FORCE_FILE_TOKEN_STORAGE_ENV: &str = "AGY_CLI_FORCE_FILE_TOKEN_STORAGE";
