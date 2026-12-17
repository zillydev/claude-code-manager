//! What the three providers' usage fetches share: how a CLI run that gave no answer reads to the user, and the words
//! plan and limit ids become.

use crate::driver::UsageFailure;
use crate::process::AskError;

/// A run with no limits in its answer: a missing program leaves the provider out; any other reason is the row's error.
pub(crate) fn failure(err: AskError) -> UsageFailure {
    match err {
        AskError::Start { missing: true, .. } => UsageFailure::Missing,
        AskError::TimedOut(within) => UsageFailure::Failed(format!("No answer within {within:?}")),
        AskError::Start { why, .. } | AskError::Unanswered(why) => UsageFailure::Failed(why),
    }
}

/// `prolite` → `Prolite`, `self_serve_business` → `Self Serve Business`: an id no table names, as words.
pub(crate) fn title_words(id: &str) -> String {
    let words = id.split(['_', '-', ' ']).filter(|w| !w.is_empty()).map(|w| {
        let mut chars = w.chars();
        chars.next().map(|c| c.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
    });
    words.collect::<Vec<_>>().join(" ")
}

/// A share in percent, as a bar fills: rounded and held to 0–100.
pub(crate) fn percent(share: f64) -> u8 {
    share.round().clamp(0.0, 100.0) as u8
}
