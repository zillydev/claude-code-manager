//! `ClaudeDriver`: one long-lived `claude -p --input-format stream-json --output-format stream-json` per session
//! (KB `agents/claude-code-headless-stream-json.md`, Claude Code 2.1.332).
//!
//! - `wire`: the argv and every line ccm writes, pure.
//! - `Translator`: sans-IO. `DriverInput`s become stdin lines; each stdout line becomes `ChatEvent`s plus the replies
//!   Claude waits on (an elicitation's decline, a protected permission's grant, an error for a request ccm cannot serve).
//! - `hostless`: one short run answering control requests with no session, which `probe` (Claude's models, commands
//!   and version before any session of it runs) and `retitle` (a fresh title for any provider's session) ask through.
//! - `title`: the `ai-title` ccm asks Claude to write for an untitled session, which `claude -p` never writes itself.
//! - `ClaudeDriver`: the process shell over `process::ChildGroup` (a stdin writer thread, a stdout reader thread, the
//!   stderr tail, the exit report).

mod activity;
mod driver;
mod hostless;
mod info;
mod outcome;
mod probe;
mod requests;
mod retitle;
mod stream;
mod tasks;
mod title;
mod translator;
mod usage;
pub mod wire;

pub use driver::{ClaudeDriver, ClaudeDriverFactory};
pub use probe::probe;
pub use retitle::{regenerate_title, title_for};
pub use title::{title_hint, titles_opted_out};
pub use translator::{Fed, Translator};
pub use usage::{parse as parse_usage, usage};

/// Environment every Claude host starts with, beside the spec's: `system/session_state_changed` is off without it.
pub const ENV: &[(&str, &str)] = &[("CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS", "1")];

/// Settings → Sessions → Claude's bypass: set to `1`, bypass permissions mode skips even the prompts it would still ask,
/// except under `--permission-prompt-tool stdio`, where the driver grants them (`Translator::skips_protected_prompts`).
pub const SKIP_PERMISSIONS_ENV: &str = "CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS";
