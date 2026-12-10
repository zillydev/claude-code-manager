//! Why a regenerated title did not come (`Command::RegenerateTitle`), each said as the row's short danger line.

use serde::{Deserialize, Serialize};

/// The longest reason a row shows after `Couldn't regenerate: `.
const WHY_MAX: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum TitleFailure {
    /// The session's own conversation is too short to name (Claude would answer `{title: null}`).
    TooShort,
    /// No Claude Code to ask.
    Missing,
    SignedOut,
    TimedOut,
    /// Anything else: Claude refused, ended without answering, or could not start.
    Failed(String),
    /// An automatic ask while the CLI's environment switches Claude's titling off; a manual one never answers it.
    OptedOut,
}

impl TitleFailure {
    /// What the row says after `Couldn't regenerate: `.
    pub fn why(&self) -> String {
        match self {
            TitleFailure::TooShort => "not enough conversation to name".to_owned(),
            TitleFailure::Missing => "Claude Code is not installed".to_owned(),
            TitleFailure::SignedOut => "Claude Code is signed out".to_owned(),
            TitleFailure::TimedOut => "timed out".to_owned(),
            TitleFailure::Failed(why) => crate::naming::one_line(why).chars().take(WHY_MAX).collect(),
            TitleFailure::OptedOut => "Claude Code's titling is switched off".to_owned(),
        }
    }
}
