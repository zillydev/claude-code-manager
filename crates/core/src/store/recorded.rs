//! What a CLI records of a session beyond its `Doc`, for the CLIs whose files say it turn by turn and call by call: where
//! it ran, each turn's model, effort and tokens, each call's times, and how long each finished turn ran.

use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use chrono::{DateTime, Utc};

use super::{codex, opencode};
use crate::session::reader::Doc;
use crate::session::render::ToolTokens;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Recorded {
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub version: Option<String>,
    /// The session a fork was made from.
    pub forked_from: Option<String>,
    /// One per `Doc` turn.
    pub turns: Vec<TurnRecord>,
    /// By call id.
    pub calls: HashMap<String, CallRecord>,
    pub completions: Vec<Completion>,
    /// Whether its last turn completed; `None` with none.
    pub ended: Option<bool>,
    /// Tokens the session used that none of `turns` carries, such as a compaction's.
    pub loose: Usage,
    pub compactions: Vec<Compacted>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnRecord {
    pub model: Option<String>,
    pub effort: Option<String>,
    /// An assistant turn's responses, each counted once; `None` for any other turn.
    pub usage: Option<Usage>,
    /// The user stopped the agent here.
    pub interrupted: bool,
    /// What the turn is known by in every fork that holds it; `None` where a fork copies none.
    pub key: Option<TurnKey>,
}

/// The first of a turn's stored messages, which a fork copies whole even where it cuts the turn short.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnKey {
    pub at: DateTime<Utc>,
    /// What tells it from another session's message of the same moment.
    pub said: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CallRecord {
    pub started: Option<DateTime<Utc>>,
    pub completed: Option<DateTime<Utc>>,
    pub exit_code: Option<i64>,
    pub context_tokens: Option<ToolTokens>,
    /// The user turned the call down or stopped it.
    pub declined: bool,
    /// The subagent it started or wrote to.
    pub agent: Option<String>,
}

/// A completed turn, as the CLI counts turns: the `Doc` turn it ended on, when, and how long it ran.
#[derive(Debug, Clone, PartialEq)]
pub struct Completion {
    pub turn: usize,
    pub at: Option<DateTime<Utc>>,
    pub duration_ms: i64,
}

/// A compaction: the `Doc` turn it follows, when, what asked for it, and the context it emptied.
#[derive(Debug, Clone, PartialEq)]
pub struct Compacted {
    pub after: Option<usize>,
    pub at: Option<DateTime<Utc>>,
    pub trigger: Option<String>,
    pub context: Option<u64>,
}

/// Tokens with cached input as part of input, and reasoning as part of output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    pub cache_write: u64,
}

impl Usage {
    pub(crate) fn add(&mut self, u: Usage) {
        self.input += u.input;
        self.cached += u.cached;
        self.output += u.output;
        self.cache_write += u.cache_write;
    }

    /// Input, output, cache write and cache read as the store counts them: input without its cached part.
    pub fn columns(&self) -> [u64; 4] {
        [self.input.saturating_sub(self.cached), self.output, self.cache_write, self.cached]
    }
}

/// The Codex or OpenCode session at `path` and what its CLI recorded of it, from one read.
pub fn read_recorded(path: &Path) -> Result<(Doc, Recorded)> {
    match opencode::Locator::parse(path) {
        Some(session) => opencode::read(&session).map(opencode::Reading::into_recorded),
        None => codex::read(path).map(codex::Reading::into_recorded),
    }
}
