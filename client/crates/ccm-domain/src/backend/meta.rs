//! The user's own data about sessions, never written into a CLI's files: tags, aliases, notes, bookmarks, appearance
//! modes and archive marks (`<config>/session-meta.json`). Writes are a 3-way merge against the caller's `base`, so two
//! windows editing at once both land.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::session::SessionId;

/// A partial file fills the missing fields from `Default`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MetaDoc {
    pub version: u32,
    pub tags: Vec<TagDef>,
    /// Keyed by session id.
    pub sessions: BTreeMap<String, SessionMeta>,
}

impl Default for MetaDoc {
    fn default() -> MetaDoc {
        MetaDoc { version: 1, tags: Vec::new(), sessions: BTreeMap::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagDef {
    pub name: String,
    pub color: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMeta {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub promoted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Message uuids (a turn's head uuid), in the order they were added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bookmarks: Vec<String>,
    /// The appearance mode's id this session shows in; none follows Settings' `default_mode`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// The questions the user closed unanswered (`SessionRow::open_asks`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closed_asks: Vec<String>,
    /// When the user archived it, epoch milliseconds: a turn newer than that brings it back (`archive::archived`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at_ms: Option<u64>,
}

impl SessionMeta {
    /// The questions `row`'s session still asks that its CLI does not wait on: those `meta` holds no ✕ for.
    pub fn open_asks<'a>(meta: Option<&'a SessionMeta>, row: &'a crate::SessionRow) -> impl Iterator<Item = &'a String> {
        row.open_asks.iter().filter(move |ask| !meta.is_some_and(|m| m.closed_asks.contains(ask)))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum MetaCommand {
    /// Answered by `Event::Meta` with the stored document.
    Load,
    /// Store `next`, merged against `base` (the document the caller edited) and whatever is stored now.
    Save {
        base: MetaDoc,
        next: MetaDoc,
    },
    /// Shorthands built on `Save` by the backend for one session.
    SetAlias {
        session: SessionId,
        alias: Option<String>,
    },
    SetNote {
        session: SessionId,
        note: Option<String>,
    },
    SetTags {
        session: SessionId,
        tags: Vec<String>,
    },
    ToggleBookmark {
        session: SessionId,
        message: String,
    },
    SetMode {
        session: SessionId,
        mode: Option<String>,
    },
    /// The user closed question `ask` unanswered.
    CloseAsk {
        session: SessionId,
        ask: String,
    },
    SetPromoted {
        session: SessionId,
        promoted: bool,
    },
    /// Archives `sessions` as of `at_ms`, or brings them back with none. Only a daemon that offers `wire::ARCHIVE` takes it.
    SetArchived {
        sessions: Vec<SessionId>,
        at_ms: Option<u64>,
    },
    /// A CLI rename carries session metadata to the new id, filling in what it lacks.
    Rekey {
        from: SessionId,
        to: SessionId,
    },
}
