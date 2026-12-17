//! `codex app-server --stdio`: JSON-RPC lines without the `jsonrpc` member, as `kb/agents/codex-app-server-protocol.md`
//! (codex-cli 0.175.0) and the recordings in `tests/fixtures/codex-wire/` describe it.
//!
//! - `rpc`: the lines the client writes; parsing is `crate::rpc`'s.
//! - `probe`: `initialize` then `model/list`, which lists the models before any session of Codex runs.
//! - `native`: `thread/fork` and `thread/archive`, each in one short run.
//! - `translate`: the sans-IO translator, wire lines in, `ChatEvent`s and lines to write out.
//! - `title`: when an untitled session asks Claude for a title, which the translator sets as the thread's name.
//! - `driver`: `CodexDriver`, the translator in the shared process shell, and the `DriverFactory`.

mod driver;
pub mod native;
mod probe;
pub mod rpc;
mod title;
pub mod translate;
pub mod usage;

pub use driver::{CodexDriver, CodexDriverFactory};
pub use native::HELD_ELSEWHERE;
pub use probe::{Page, models_page, probe};
pub use title::untitled;
pub use translate::Translator;
pub use usage::usage;

/// The arguments the driver adds after `DriverSpec::program_args`.
pub const APP_SERVER_ARGS: [&str; 2] = ["app-server", "--stdio"];

/// The variables `codex` must never inherit: a Claude bypass flag would leak into the tools Codex runs.
pub const ENV_REMOVE: [&str; 1] = [crate::claude::SKIP_PERMISSIONS_ENV];

/// The variable naming the folder Codex keeps its sessions, settings and sign-in in.
pub const HOME_ENV: &str = "CODEX_HOME";

/// Why a listed session whose rollout left `sessions/` (archived or deleted since it was listed) takes no prompt: a
/// fresh thread would carry it on under a new id, unrelated to it.
pub const GONE: &str = "This Codex session was archived or deleted; it can't be continued here.";
