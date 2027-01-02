//! `session-meta.json`: the user's tags, aliases, notes, bookmarks, appearance modes and archive marks. Never written into a CLI's own
//! files (a live CLI writes those). Every write is read, merge (`merge::merged`) and write under the file's process-wide
//! lock, and raises the rev only when the file changed, so windows hearing saves and replies out of order keep the newest.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ccm_domain::SessionId;
use ccm_domain::backend::meta::{MetaCommand, MetaDoc, TagDef};
use serde::Serialize;

use super::file::{self, OnDisk};
use super::merge;
use crate::timing;

/// Tag colors that read on both themes; a tag created without one takes the least used.
pub const TAG_PALETTE: [&str; 8] = ["#e5534b", "#f0883e", "#d4a72c", "#57ab5a", "#39c5cf", "#539bf5", "#986ee2", "#e275ad"];

/// The prefix of an Agy `+ New` tab's key before it binds to a conversation.
pub const PENDING_PREFIX: &str = "pending:";

/// The stored document with its revision, as `Event::Meta` carries it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Stored {
    /// Raised by every write this process makes to the file.
    pub rev: u64,
    /// The document as the file now holds it.
    pub doc: MetaDoc,
}

/// The meta file at one path. Clones and other stores on the same path share its lock and rev.
#[derive(Clone, Debug)]
pub struct MetaStore {
    path: PathBuf,
    rev: Arc<Mutex<u64>>,
}

/// Whether the meta file at `path` gives any of `sessions` an alias (a Rename), read without its lock or a write: a
/// missing or malformed file gives none.
pub fn aliased<'a>(path: &Path, sessions: impl IntoIterator<Item = &'a str>) -> bool {
    let Ok(OnDisk::Doc(doc)) = file::read_doc::<MetaDoc>(path) else { return false };
    sessions.into_iter().any(|id| doc.sessions.get(id).and_then(|m| m.alias.as_deref()).is_some_and(|a| !a.trim().is_empty()))
}

impl MetaStore {
    /// The file at `path`; nothing is read until the first call.
    pub fn new(path: impl Into<PathBuf>) -> MetaStore {
        let path = path.into();
        let rev = file::lock_for(&path);
        MetaStore { path, rev }
    }

    /// The file this store reads and writes.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The stored document. A missing file is created with defaults (best effort: a config dir that can't be written
    /// still answers defaults); a malformed one reads as defaults and is left for the user until a save heals it. An
    /// unreadable file is an error.
    pub fn load(&self) -> io::Result<Stored> {
        let rev = file::hold(&self.rev);
        let doc = match file::read_doc::<MetaDoc>(&self.path)? {
            OnDisk::Doc(doc) => doc,
            OnDisk::Malformed => MetaDoc::default(),
            OnDisk::Missing => {
                if let Err(e) = file::write_json(&self.path, &MetaDoc::default()) {
                    eprintln!("[meta] could not create {}: {e}", self.path.display());
                }
                MetaDoc::default()
            }
        };
        Ok(Stored { rev: *rev, doc })
    }

    /// Writes what a window changed from `base` to `next` onto the stored document (see `merge::merged`). A malformed
    /// file is set aside and replaced by `base` with the change, so the save heals it without dropping the window's copy.
    pub fn save(&self, base: &MetaDoc, next: MetaDoc) -> io::Result<Stored> {
        self.update(Some(base), |current| merge::merged(current.clone(), base, next))
    }

    /// Answers a `Command::Meta`. The one-session shorthands edit the stored document as a window holding it would.
    pub fn apply(&self, command: MetaCommand) -> io::Result<Stored> {
        match command {
            MetaCommand::Load => self.load(),
            MetaCommand::Save { base, next } => self.save(&base, next),
            // The window's copy is what `load` showed it: defaults when the file did not parse.
            shorthand => self.update(Some(&MetaDoc::default()), |current| edited(current, shorthand)),
        }
    }

    /// Run once at startup, never in `load` (each new window loads while another's pending tab is live): removes temps
    /// a crashed save left and the entries of pending tabs that closed before binding. A malformed file is left alone.
    pub fn startup_sweep(&self) -> io::Result<Stored> {
        file::sweep_stale_tmps(&self.path, timing::STALE_TMP_AGE);
        self.update(None, |doc| {
            let mut doc = doc.clone();
            doc.sessions.retain(|id, _| !id.starts_with(PENDING_PREFIX));
            doc
        })
    }

    pub(crate) fn automatic_title(&self, session: SessionId, title: String) -> io::Result<Stored> {
        self.update(None, |current| {
            if current.sessions.get(session.as_str()).is_some_and(|m| m.alias.is_some()) {
                return current.clone();
            }
            edited(current, MetaCommand::SetAlias { session, alias: Some(title) })
        })
    }

    /// Gives the fork `to` its source's tags and the alias `name`; an alias, a note, bookmarks and an archive mark are not
    /// inherited.
    pub(crate) fn fork(&self, from: &SessionId, to: &SessionId, name: Option<&str>) -> io::Result<Stored> {
        self.update(None, |current| {
            let tags = current.sessions.get(from.as_str()).map(|m| m.tags.clone()).unwrap_or_default();
            let mut doc = current.clone();
            if !tags.is_empty() {
                doc = edited(&doc, MetaCommand::SetTags { session: to.clone(), tags });
            }
            if let Some(name) = name {
                doc = edited(&doc, MetaCommand::SetAlias { session: to.clone(), alias: Some(name.to_owned()) });
            }
            doc
        })
    }

    /// Archives each session as of its own time, in one write.
    pub(crate) fn archive(&self, marks: &BTreeMap<SessionId, u64>) -> io::Result<Stored> {
        self.update(Some(&MetaDoc::default()), |current| {
            let mut doc = current.clone();
            for (id, at) in marks {
                doc.sessions.entry(id.to_string()).or_default().archived_at_ms = Some(*at);
            }
            doc
        })
    }

    /// Brings back the sessions `seen` names with the archive mark each had when read: one archived afresh since stays.
    pub(crate) fn resurface(&self, seen: &BTreeMap<String, u64>) -> io::Result<Stored> {
        self.update(None, |current| {
            let mut doc = current.clone();
            for (id, at) in seen {
                if let Some(entry) = doc.sessions.get_mut(id) {
                    entry.archived_at_ms.take_if(|now| now == at);
                }
            }
            merge::normalized(doc)
        })
    }

    /// Reads, changes and writes under the lock, so no other change lands between the read and the write. A file that
    /// does not parse is set aside and replaced by `change` of `unparsed`; with no `unparsed` nothing is written over
    /// it. A file that can't be read is never written over.
    fn update(&self, unparsed: Option<&MetaDoc>, change: impl FnOnce(&MetaDoc) -> MetaDoc) -> io::Result<Stored> {
        let mut rev = file::hold(&self.rev);
        let (current, healing) = match file::read_doc::<MetaDoc>(&self.path)? {
            OnDisk::Doc(doc) => (doc, false),
            OnDisk::Missing => (MetaDoc::default(), false),
            OnDisk::Malformed => {
                let Some(copy) = unparsed else {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{} does not parse", self.path.display())));
                };
                file::set_aside(&self.path)?;
                (copy.clone(), true)
            }
        };
        let doc = change(&current);
        if doc != current || healing {
            file::write_json(&self.path, &doc)?;
            *rev += 1;
        }
        Ok(Stored { rev: *rev, doc })
    }
}

/// What `command` makes of the stored document `current`: a save merged against its base (`merge::merged`), a
/// one-session shorthand applied to it; `Load` leaves it as it is.
pub fn edited(current: &MetaDoc, command: MetaCommand) -> MetaDoc {
    let doc = match command {
        MetaCommand::Load => return current.clone(),
        MetaCommand::Save { base, next } => return merge::merged(current.clone(), &base, next),
        MetaCommand::SetAlias { session, alias } => with_entry(current, session.as_str(), |e| e.alias = trimmed(alias)),
        MetaCommand::SetNote { session, note } => with_entry(current, session.as_str(), |e| e.note = trimmed(note)),
        MetaCommand::SetTags { session, tags } => with_tags(current, session.as_str(), &tags),
        MetaCommand::ToggleBookmark { session, message } => {
            with_entry(current, session.as_str(), |e| match e.bookmarks.iter().position(|b| *b == message) {
                Some(at) => drop(e.bookmarks.remove(at)),
                None => e.bookmarks.push(message),
            })
        }
        MetaCommand::CloseAsk { session, ask } => with_entry(current, session.as_str(), |e| {
            if !e.closed_asks.contains(&ask) {
                e.closed_asks.push(ask);
            }
        }),
        MetaCommand::SetPromoted { session, promoted } => with_entry(current, session.as_str(), |e| {
            e.promoted = promoted;
            // Under its owner again it hides and shows with it, so a mark of its own would surprise the next Keep.
            if !promoted {
                e.archived_at_ms = None;
            }
        }),
        MetaCommand::SetArchived { sessions, at_ms } => {
            let mut doc = current.clone();
            for session in sessions {
                doc.sessions.entry(session.into()).or_default().archived_at_ms = at_ms;
            }
            doc
        }
        MetaCommand::SetMode { session, mode } => with_entry(current, session.as_str(), |e| e.mode = mode),
        MetaCommand::Rekey { from, to } => rekeyed(current, from.as_str(), to.as_str()),
    };
    merge::normalized(doc)
}

/// A typed alias or note, trimmed; blank is none.
fn trimmed(text: Option<String>) -> Option<String> {
    text.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty())
}

fn with_entry(doc: &MetaDoc, session: &str, edit: impl FnOnce(&mut ccm_domain::backend::meta::SessionMeta)) -> MetaDoc {
    let mut doc = doc.clone();
    edit(doc.sessions.entry(session.to_owned()).or_default());
    doc
}

/// `from`'s entry moved under `to`: `to`'s own alias, note and mode win, and tags, bookmarks and closed questions
/// join, `to`'s first.
fn rekeyed(doc: &MetaDoc, from: &str, to: &str) -> MetaDoc {
    let mut doc = doc.clone();
    let Some(moved) = doc.sessions.remove(from) else { return doc };
    let e = doc.sessions.entry(to.to_owned()).or_default();
    e.promoted |= moved.promoted;
    e.archived_at_ms = e.archived_at_ms.max(moved.archived_at_ms);
    e.alias = e.alias.take().or(moved.alias);
    e.note = e.note.take().or(moved.note);
    e.mode = e.mode.take().or(moved.mode);
    for (list, joins) in [(&mut e.tags, moved.tags), (&mut e.bookmarks, moved.bookmarks), (&mut e.closed_asks, moved.closed_asks)] {
        for item in joins {
            if !list.contains(&item) {
                list.push(item);
            }
        }
    }
    doc
}

/// Sets a session's tags (trimmed, blank and repeated names dropped) and registers each new name, in one write.
fn with_tags(doc: &MetaDoc, session: &str, names: &[String]) -> MetaDoc {
    let mut tags: Vec<String> = Vec::new();
    for name in names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
        if !tags.iter().any(|t| t == name) {
            tags.push(name.to_owned());
        }
    }
    let mut doc = with_entry(doc, session, |e| e.tags = tags.clone());
    for name in tags {
        if !doc.tags.iter().any(|t| t.name == name) {
            let color = next_palette_color(&doc.tags).to_owned();
            doc.tags.push(TagDef { name, color, archived: false });
        }
    }
    doc
}

/// The palette color fewest registered tags use, the earliest on a tie.
pub fn next_palette_color(tags: &[TagDef]) -> &'static str {
    let uses = |color: &str| tags.iter().filter(|t| t.color == color).count();
    TAG_PALETTE.iter().copied().min_by_key(|c| uses(c)).unwrap_or(TAG_PALETTE[0])
}
