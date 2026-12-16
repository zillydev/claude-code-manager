//! The composer's data that outlives a window (`<config>/composer.json`): each session's unsent draft and model pick,
//! the start screen's draft per folder and its pick per folder and provider tab, and each provider's default pick. Writes go per key and the last writer wins,
//! so two windows editing different sessions never clobber each other.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::session::{Provider, SessionId};

/// Drafts and picks untouched this long are dropped when the file is loaded.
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
    /// By key: a session id, `new:<cwd>#<provider>` or `default:<provider>`.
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

/// The model, effort and ultracode chosen for a session (or saved as a provider's default). A pick with no part still keeps
/// its time, so a transcript's `/model` from before it is never taken over it. Unknown keys (a `mode` an older pick
/// stored) are ignored on load.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    /// Claude's ultracode.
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
    /// The draft under `from` moves to `to` (a rekey, a start screen shown or left), only into an empty box: one that
    /// already holds text keeps its own. Picks stay: a start screen's are its tabs' (`start_key`).
    MoveDraft { from: String, to: String },
    /// Stores `pick` under `key`; `None` removes it.
    SetPick { key: String, pick: Option<Pick> },
}

/// The key of a session's draft and pick.
pub fn session_key(session: &SessionId) -> String {
    session.as_str().to_owned()
}

/// The key a new session's start screen in `cwd` keeps its draft under.
pub fn folder_key(cwd: &str) -> String {
    format!("{NEW_PREFIX}{cwd}")
}

/// The key a new session's start screen in `cwd` keeps `provider`'s tab's pick under.
pub fn start_key(cwd: &str, provider: Provider) -> String {
    format!("{}#{}", folder_key(cwd), provider.as_str())
}

/// The key of `provider`'s default pick.
pub fn default_key(provider: Provider) -> String {
    format!("{DEFAULT_PREFIX}{}", provider.as_str())
}

impl ComposerDoc {
    pub fn rekeyed(&self, from: &SessionId, to: &SessionId, now_ms: i64) -> Self {
        let (from, to) = (session_key(from), session_key(to));
        let mut doc = self.edited(ComposerCommand::MoveDraft { from: from.clone(), to: to.clone() }, now_ms);
        if let Some(pick) = doc.picks.remove(&from) {
            doc.picks.entry(to).or_insert(pick);
        }
        doc
    }

    /// The draft under `key`, or empty.
    pub fn draft(&self, key: &str) -> &str {
        self.drafts.get(key).map_or("", |d| d.text.as_str())
    }

    /// The pick a send under `key` replays: its own, else `ran` (what the session's file says it last ran on), else
    /// `provider`'s default, so a session started elsewhere keeps its model and effort.
    pub fn pick_for<'a>(&'a self, key: &str, provider: Provider, ran: Option<&'a Pick>) -> Option<&'a Pick> {
        self.picks.get(key).or(ran).or_else(|| self.picks.get(&default_key(provider)))
    }

    /// The provider whose start pick in `cwd` changed last, which a start screen there opens on.
    pub fn start_provider(&self, cwd: &str) -> Option<Provider> {
        let at = |p: Provider| Some((self.picks.get(&start_key(cwd, p))?.at_ms, p));
        Provider::ALL.into_iter().filter_map(at).max_by_key(|(at_ms, _)| *at_ms).map(|(_, p)| p)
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
                    doc.drafts.extend(draft.map(|d| (to, d)));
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
