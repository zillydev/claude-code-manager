//! The composer's data that outlives a window (`<config>/composer.json`): each session's unsent draft and model pick,
//! the start screen's draft per folder, and each provider's default pick. Writes go per key and the last writer wins,
//! so two windows editing different sessions never clobber each other (Tauri kept one storage key per draft).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::session::{Provider, SessionId};

/// Drafts and picks untouched this long are dropped when the file is loaded (Tauri's `MAX_AGE_MS`).
pub const MAX_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;

const NEW_PREFIX: &str = "new:";
const DEFAULT_PREFIX: &str = "default:";

/// A partial file fills the missing fields from `Default`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComposerDoc {
    pub version: u32,
    /// By key: a session id, or `new:<cwd>` for a new session's start screen.
    pub drafts: BTreeMap<String, Draft>,
    /// By key: a session id, `new:<cwd>`, or `default:claude` / `default:agy`.
    pub picks: BTreeMap<String, Pick>,
}

impl Default for ComposerDoc {
    fn default() -> ComposerDoc {
        ComposerDoc { version: 1, drafts: BTreeMap::new(), picks: BTreeMap::new() }
    }
}

/// Text the box holds and has not sent; never empty in a stored document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub text: String,
    /// When it last changed, epoch ms.
    pub at_ms: i64,
}

/// The model, effort, mode and ultracode chosen for a session (or as a provider's default). A pick with no part still keeps its
/// time, so a transcript's `/model` from before it is never taken over it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    /// Claude's ultracode, for this session only: a provider's default never holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ultracode: Option<bool>,
    pub at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ComposerCommand {
    /// Answered by `Event::Composer` with the stored document.
    Load,
    /// The box under `key` now holds `text`; an empty text removes the draft.
    SetDraft { key: String, text: String },
    /// The draft and pick under `from` move to `to` (a rekey, a start screen's first send), each only into an empty
    /// slot: a box that already holds text, or a session already picked, keeps its own.
    MoveDraft { from: String, to: String },
    /// Stores `pick` under `key`; `None` removes it.
    SetPick { key: String, pick: Option<Pick> },
}

/// The key of a session's draft and pick.
pub fn session_key(session: &SessionId) -> String {
    session.as_str().to_owned()
}

/// The key a new session's start screen in `cwd` keeps its draft and pick under.
pub fn folder_key(cwd: &str) -> String {
    format!("{NEW_PREFIX}{cwd}")
}

/// The key of `provider`'s default pick.
pub fn default_key(provider: Provider) -> String {
    format!("{DEFAULT_PREFIX}{}", provider.as_str())
}

impl ComposerDoc {
    /// The draft under `key`, or empty.
    pub fn draft(&self, key: &str) -> &str {
        self.drafts.get(key).map_or("", |d| d.text.as_str())
    }

    /// The pick a send under `key` replays: its own, else `provider`'s default.
    pub fn pick_for(&self, key: &str, provider: Provider) -> Option<&Pick> {
        self.picks.get(key).or_else(|| self.picks.get(&default_key(provider)))
    }

    /// What `command`, applied at `now_ms`, makes of this document; `Load` leaves it as it is.
    pub fn edited(&self, command: ComposerCommand, now_ms: i64) -> ComposerDoc {
        let mut doc = self.clone();
        match command {
            ComposerCommand::Load => {}
            ComposerCommand::SetDraft { key, text } if text.is_empty() => drop(doc.drafts.remove(&key)),
            ComposerCommand::SetDraft { key, text } => {
                if doc.draft(&key) != text {
                    doc.drafts.insert(key, Draft { text, at_ms: now_ms });
                }
            }
            ComposerCommand::MoveDraft { from, to } if from == to => {}
            ComposerCommand::MoveDraft { from, to } => {
                if !doc.draft(&from).is_empty() && doc.draft(&to).trim().is_empty() {
                    let draft = doc.drafts.remove(&from).map(|d| Draft { at_ms: now_ms, ..d });
                    doc.drafts.extend(draft.map(|d| (to.clone(), d)));
                }
                if !doc.picks.contains_key(&to)
                    && let Some(pick) = doc.picks.remove(&from)
                {
                    doc.picks.insert(to, pick);
                }
            }
            ComposerCommand::SetPick { key, pick: Some(pick) } => drop(doc.picks.insert(key, pick)),
            ComposerCommand::SetPick { key, pick: None } => drop(doc.picks.remove(&key)),
        }
        doc
    }

    /// This document without the drafts and picks untouched for more than `MAX_AGE_MS` at `now_ms`. A provider's
    /// default pick is the user's setting, not a leftover, so it never ages out.
    pub fn swept(&self, now_ms: i64) -> ComposerDoc {
        let fresh = |at_ms: i64| now_ms.saturating_sub(at_ms) <= MAX_AGE_MS;
        let mut doc = self.clone();
        doc.drafts.retain(|_, d| fresh(d.at_ms) && !d.text.is_empty());
        doc.picks.retain(|key, p| key.starts_with(DEFAULT_PREFIX) || fresh(p.at_ms));
        doc
    }
}

#[cfg(test)]
mod tests;
