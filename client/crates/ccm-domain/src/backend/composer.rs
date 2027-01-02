//! The composer's data that outlives a window (`<config>/composer.json`): each session's unsent draft, stashed prompts
//! and model pick, the start screen's draft and stashes per folder and its pick per folder and provider tab, and each
//! provider's default pick. Writes go per key and the last writer wins, so two windows editing different sessions never
//! clobber each other.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::session::{Provider, SessionId};

/// Drafts, stashes and picks untouched this long are dropped when the file is loaded.
pub const MAX_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Maximum number of stashed prompts kept per session/folder key (LIFO; oldest evicted).
pub const STASH_MAX_ITEMS: usize = 20;

const NEW_PREFIX: &str = "new:";
const LAZY_PREFIX: &str = "lazy:";
const DEFAULT_PREFIX: &str = "default:";

/// A partial file fills the missing fields from `Default`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComposerDoc {
    pub version: u32,
    /// By key: a session id, or a start screen's, `new:<cwd>` or a `lazy_key`.
    pub drafts: BTreeMap<String, Draft>,
    /// By key: a session id, a start screen's key and `#<provider>`, or `default:<provider>`.
    pub picks: BTreeMap<String, Pick>,
    /// By key: a session id, or a start screen's (one target's screens share their first's). Newest first (LIFO).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub stashes: BTreeMap<String, Vec<StashEntry>>,
    /// By start screen's key: the workspace its first send asked for and has not started a session in.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub creations: BTreeMap<String, Creation>,
}

/// What the registry knows the making of a workspace by (`ProjectAction::CreateWorkspace::creation`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Creation {
    pub id: String,
    /// When it was last asked for, epoch ms.
    pub at_ms: i64,
}

impl Default for ComposerDoc {
    fn default() -> ComposerDoc {
        ComposerDoc { version: 1, drafts: BTreeMap::new(), picks: BTreeMap::new(), stashes: BTreeMap::new(), creations: BTreeMap::new() }
    }
}

/// Text and images the box holds and has not sent; never empty in a stored document.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<StashAttachment>,
    /// When it last changed, epoch ms.
    pub at_ms: i64,
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.attachments.is_empty()
    }

    /// Nothing in it is worth keeping another draft out for: whitespace alone.
    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty() && self.attachments.is_empty()
    }
}

/// Metadata for an image attached to a draft or a stashed prompt; its bytes live in `<config>/stash-attachments/<blob>`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashAttachment {
    /// Content-addressed filename `<sha256>.<ext>` under `<config>/stash-attachments/`.
    pub blob: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub media_type: String,
    pub bytes: usize,
}

/// One stashed composer draft (text and/or image attachments), never empty in a stored document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashEntry {
    pub id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<StashAttachment>,
    /// When it was stashed, epoch ms.
    pub at_ms: i64,
}

impl StashEntry {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.attachments.is_empty()
    }

    pub fn same_content(&self, other: &StashEntry) -> bool {
        self.text.trim() == other.text.trim()
            && self.attachments.len() == other.attachments.len()
            && self.attachments.iter().zip(&other.attachments).all(|(a, b)| a.blob == b.blob)
    }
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
    /// Codex's Fast (`priority`) service tier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast: Option<bool>,
    pub at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ComposerCommand {
    /// Answered by `Event::Composer` with the stored document.
    Load,
    /// The box under `key` now holds `text` and `attachments`; neither removes the draft.
    SetDraft {
        key: String,
        #[serde(default)]
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<StashAttachment>,
    },
    /// The draft under `from` moves to `to` (a rekey, a start screen shown or left), only into an empty box: one that
    /// already holds text or an image keeps its own. Picks stay: a start screen's are its tabs' (`start_key`).
    MoveDraft { from: String, to: String },
    /// Stores `pick` under `key`; `None` removes it.
    SetPick { key: String, pick: Option<Pick> },
    /// Pushes `entry` to the top of `key`'s stash stack (deduping identical content and capping at `STASH_MAX_ITEMS`).
    PushStash { key: String, entry: StashEntry },
    /// Removes the stashed prompt `id` under `key`.
    RemoveStash { key: String, id: String },
    /// Removes every stashed prompt under `key`.
    ClearStashes { key: String },
    /// The first send under `key` asks for a workspace as `id`; `None` once it got there or was given up. Only a daemon
    /// that offers `wire::CREATIONS` takes it.
    SetCreation { key: String, id: Option<String> },
}

/// The key of a session's draft and pick.
pub fn session_key(session: &SessionId) -> String {
    session.as_str().to_owned()
}

/// The key a new session's start screen in `cwd` keeps its draft under.
pub fn folder_key(cwd: &str) -> String {
    format!("{NEW_PREFIX}{cwd}")
}

/// The key a start screen keeps its draft under whose workspace is made on the first send. Windows on one target take a
/// `seat` each, so none writes over another's draft.
pub fn lazy_key(space: &str, repo: Option<&str>, seat: u32) -> String {
    match (repo, seat) {
        (None, 0) => format!("{LAZY_PREFIX}{space}"),
        (Some(repo), 0) => format!("{LAZY_PREFIX}{space}:{repo}"),
        (repo, seat) => format!("{LAZY_PREFIX}{space}:{}:{seat}", repo.unwrap_or_default()),
    }
}

/// What a new automation's `lazy_key` takes for its space, so its draft is never an ordinary workspace's: no space's name
/// holds a slash.
pub fn automation_space(space: &str) -> String {
    format!("automation/{space}")
}

/// The seat `key` is of, if it is one of this target's `lazy_key`s.
pub fn lazy_seat(space: &str, repo: Option<&str>, key: &str) -> Option<u32> {
    let after = key.strip_prefix(LAZY_PREFIX)?.strip_prefix(space)?;
    let seat = match (repo, after) {
        (None, "") => 0,
        (Some(repo), after) if after.strip_prefix(':') == Some(repo) => 0,
        (repo, after) => after.strip_prefix(':')?.strip_prefix(repo.unwrap_or_default())?.strip_prefix(':')?.parse().ok()?,
    };
    (lazy_key(space, repo, seat) == key).then_some(seat)
}

/// The key a start screen keeps `provider`'s tab's pick under, `screen` being its draft's key.
pub fn tab_key(screen: &str, provider: Provider) -> String {
    format!("{screen}#{}", provider.as_str())
}

/// The key a new session's start screen in `cwd` keeps `provider`'s tab's pick under.
pub fn start_key(cwd: &str, provider: Provider) -> String {
    tab_key(&folder_key(cwd), provider)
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

    /// The text of the draft under `key`, or empty.
    pub fn draft(&self, key: &str) -> &str {
        self.drafts.get(key).map_or("", |d| d.text.as_str())
    }

    /// The images of the draft under `key`.
    pub fn draft_attachments(&self, key: &str) -> &[StashAttachment] {
        self.drafts.get(key).map_or(&[], |d| d.attachments.as_slice())
    }

    /// Whether the draft under `key` holds an image or more than whitespace.
    pub fn has_draft(&self, key: &str) -> bool {
        self.drafts.get(key).is_some_and(|d| !d.is_blank())
    }

    /// The stashed prompts under `key`, newest first.
    pub fn stashes(&self, key: &str) -> &[StashEntry] {
        self.stashes.get(key).map_or(&[], Vec::as_slice)
    }

    /// What the first send under `key` last asked for its workspace as, until it got there.
    pub fn creation(&self, key: &str) -> Option<&str> {
        self.creations.get(key).map(|c| c.id.as_str())
    }

    /// Every attachment blob filename any draft or stashed prompt in this document names: only these files are kept.
    pub fn blobs(&self) -> BTreeSet<&str> {
        let drafts = self.drafts.values().flat_map(|d| &d.attachments);
        let stashes = self.stashes.values().flatten().flat_map(|e| &e.attachments);
        drafts.chain(stashes).map(|a| a.blob.as_str()).collect()
    }

    /// The pick that answers a send under `key`: its own, else `ran` (what the session's file says it last ran on), else
    /// `provider`'s default, so a session started elsewhere keeps its model and effort. One that keeps its settings
    /// itself takes the default only while it is `new`.
    pub fn pick_for<'a>(&'a self, key: &str, provider: Provider, ran: Option<&'a Pick>, new: bool) -> Option<&'a Pick> {
        let default = || self.picks.get(&default_key(provider)).filter(|_| new || !provider.keeps_settings());
        self.picks.get(key).or(ran).or_else(default)
    }

    /// `pick_for` as a send replays it: a session that keeps its settings is told only what was picked for it, as another
    /// client may have switched it since `ran`.
    pub fn replay_for<'a>(&'a self, key: &str, provider: Provider, ran: Option<&'a Pick>, new: bool) -> Option<&'a Pick> {
        self.pick_for(key, provider, ran.filter(|_| !provider.keeps_settings()), new)
    }

    /// The provider whose start pick in `cwd` changed last, which a start screen there opens on.
    pub fn start_provider(&self, cwd: &str) -> Option<Provider> {
        self.last_tab(&folder_key(cwd))
    }

    /// The provider whose pick on the start screen keyed `screen` changed last.
    pub fn last_tab(&self, screen: &str) -> Option<Provider> {
        let at = |p: Provider| Some((self.picks.get(&tab_key(screen, p))?.at_ms, p));
        Provider::ALL.into_iter().filter_map(at).max_by_key(|(at_ms, _)| *at_ms).map(|(_, p)| p)
    }

    /// What `command`, applied at `now_ms`, makes of this document; `Load` leaves it as it is.
    pub fn edited(&self, command: ComposerCommand, now_ms: i64) -> ComposerDoc {
        let mut doc = self.clone();
        match command {
            ComposerCommand::Load => {}
            ComposerCommand::SetDraft { key, text, attachments } => {
                let draft = Draft { text, attachments, at_ms: now_ms };
                if draft.is_empty() {
                    doc.drafts.remove(&key);
                } else if doc.draft(&key) != draft.text || doc.draft_attachments(&key) != draft.attachments {
                    doc.drafts.insert(key, draft);
                }
            }
            ComposerCommand::MoveDraft { from, to } if from == to => {}
            ComposerCommand::MoveDraft { from, to } => {
                if doc.drafts.get(&from).is_some_and(|d| !d.is_empty()) && !doc.has_draft(&to) {
                    let draft = doc.drafts.remove(&from).map(|d| Draft { at_ms: now_ms, ..d });
                    doc.drafts.extend(draft.map(|d| (to.clone(), d)));
                }
                if let Some(moved) = doc.stashes.remove(&from) {
                    let target = doc.stashes.entry(to).or_default();
                    merge_stashes(target, moved);
                    if target.is_empty() {
                        doc.stashes.retain(|_, v| !v.is_empty());
                    }
                }
            }
            ComposerCommand::SetPick { key, pick: Some(pick) } => drop(doc.picks.insert(key, pick)),
            ComposerCommand::SetPick { key, pick: None } => drop(doc.picks.remove(&key)),
            ComposerCommand::PushStash { key, mut entry } => {
                if !entry.is_empty() {
                    entry.at_ms = now_ms;
                    let list = doc.stashes.entry(key).or_default();
                    list.retain(|e| e.id != entry.id && !e.same_content(&entry));
                    list.insert(0, entry);
                    list.truncate(STASH_MAX_ITEMS);
                }
            }
            ComposerCommand::RemoveStash { key, id } => {
                if let Some(list) = doc.stashes.get_mut(&key) {
                    list.retain(|e| e.id != id);
                    if list.is_empty() {
                        doc.stashes.remove(&key);
                    }
                }
            }
            ComposerCommand::ClearStashes { key } => drop(doc.stashes.remove(&key)),
            ComposerCommand::SetCreation { key, id: Some(id) } => drop(doc.creations.insert(key, Creation { id, at_ms: now_ms })),
            ComposerCommand::SetCreation { key, id: None } => drop(doc.creations.remove(&key)),
        }
        doc
    }

    /// This document without the drafts, stashes, creations and picks untouched for more than `MAX_AGE_MS` at `now_ms`. A
    /// provider's default pick is the user's setting, not a leftover, so it never ages out.
    pub fn swept(&self, now_ms: i64) -> ComposerDoc {
        let fresh = |at_ms: i64| now_ms.saturating_sub(at_ms) <= MAX_AGE_MS;
        let mut doc = self.clone();
        doc.drafts.retain(|_, d| fresh(d.at_ms) && !d.is_empty());
        doc.picks.retain(|key, p| key.starts_with(DEFAULT_PREFIX) || fresh(p.at_ms));
        doc.creations.retain(|_, c| fresh(c.at_ms));
        doc.stashes.retain(|_, list| {
            list.retain(|e| fresh(e.at_ms) && !e.is_empty());
            !list.is_empty()
        });
        doc
    }
}

/// Prepends `incoming` ahead of `existing`, keeping newest-first order, deduplicating identical entries and capping at
/// `STASH_MAX_ITEMS`.
fn merge_stashes(existing: &mut Vec<StashEntry>, incoming: Vec<StashEntry>) {
    let mut merged = Vec::with_capacity(incoming.len() + existing.len());
    for entry in incoming.into_iter().chain(std::mem::take(existing)) {
        if !entry.is_empty() && !merged.iter().any(|e: &StashEntry| e.id == entry.id || e.same_content(&entry)) {
            merged.push(entry);
            if merged.len() == STASH_MAX_ITEMS {
                break;
            }
        }
    }
    *existing = merged;
}

#[cfg(test)]
mod tests;
