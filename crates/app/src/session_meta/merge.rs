//! A window's edit written onto the stored document. Each window edits its own copy and sends the result (`next`)
//! with the copy it started from (`base`); only what differs between the two is written, field by field, so a window
//! whose copy is stale never reverts what another window saved meanwhile.

use std::collections::{BTreeMap, BTreeSet};

use super::{SessionEntry, SessionMeta, Tag};

pub(super) fn merged(current: SessionMeta, base: &SessionMeta, next: SessionMeta) -> SessionMeta {
    if current == *base {
        return normalized(next);
    }
    let ids: BTreeSet<String> =
        current.sessions.keys().chain(base.sessions.keys()).chain(next.sessions.keys()).cloned().collect();
    let (mut current_sessions, mut next_sessions) = (current.sessions, next.sessions);
    let empty = SessionEntry::default();
    let sessions = ids
        .into_iter()
        .map(|id| {
            let c = current_sessions.remove(&id).unwrap_or_default();
            let n = next_sessions.remove(&id).unwrap_or_default();
            let b = base.sessions.get(&id).unwrap_or(&empty);
            let entry = SessionEntry {
                alias: picked(c.alias, &b.alias, n.alias),
                tags: merged_list(c.tags, &b.tags, n.tags),
                note: picked(c.note, &b.note, n.note),
                bookmarks: merged_list(c.bookmarks, &b.bookmarks, n.bookmarks),
            };
            (id, entry)
        })
        .collect();
    let tags = with_used_registered(merged_tags(&current.tags, &base.tags, &next.tags), &sessions, [&next.tags, &current.tags]);
    normalized(SessionMeta { version: next.version, tags, sessions })
}

/// What the store keeps of a document: an alias or note that is only whitespace is none, and an entry left with
/// nothing is dropped. A non-blank alias is kept exactly as typed.
pub(super) fn normalized(mut meta: SessionMeta) -> SessionMeta {
    for entry in meta.sessions.values_mut() {
        for text in [&mut entry.alias, &mut entry.note] {
            if text.as_deref().is_some_and(|t| t.trim().is_empty()) {
                *text = None;
            }
        }
    }
    meta.sessions.retain(|_, e| *e != SessionEntry::default());
    meta
}

fn picked<T: PartialEq>(current: T, base: &T, next: T) -> T {
    if next != *base {
        next
    } else {
        current
    }
}

/// A list the window changed keeps the stored items it did not remove and gains the ones it added, so two windows
/// tagging one session both land. Unchanged stored lists keep their order; a window's reorder survives only when its
/// copy was current.
fn merged_list(current: Vec<String>, base: &[String], next: Vec<String>) -> Vec<String> {
    if next == base {
        return current;
    }
    if current == base {
        return next;
    }
    let mut out: Vec<String> = current.into_iter().filter(|c| !base.contains(c) || next.contains(c)).collect();
    for n in next {
        if !base.contains(&n) && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// The registry in the window's order, merged field by field: what the window changed in a tag wins and the rest
/// keeps its stored value. Tags it left alone are gone if another window removed them, and tags another window added
/// follow at the end.
fn merged_tags(current: &[Tag], base: &[Tag], next: &[Tag]) -> Vec<Tag> {
    let find = |tags: &[Tag], name: &str| tags.iter().find(|t| t.name == name).cloned();
    let mut out = Vec::with_capacity(next.len());
    for tag in next {
        let merged = match (find(base, &tag.name), find(current, &tag.name)) {
            (Some(b), Some(c)) => Some(Tag {
                name: tag.name.clone(),
                color: picked(c.color, &b.color, tag.color.clone()),
                archived: picked(c.archived, &b.archived, tag.archived),
            }),
            (Some(b), None) => (b != *tag).then(|| tag.clone()),
            (None, _) => Some(tag.clone()),
        };
        out.extend(merged);
    }
    for tag in current {
        if find(next, &tag.name).is_none() && find(base, &tag.name).is_none() {
            out.push(tag.clone());
        }
    }
    out
}

/// Every tag a stored session holds stays registered, its entry taken from the first of `sources` that has one: a
/// stale window can tag a session with a tag another window deleted, or delete one another window just applied.
fn with_used_registered(mut tags: Vec<Tag>, sessions: &BTreeMap<String, SessionEntry>, sources: [&[Tag]; 2]) -> Vec<Tag> {
    for name in sessions.values().flat_map(|e| &e.tags) {
        if tags.iter().any(|t| t.name == *name) {
            continue;
        }
        if let Some(tag) = sources.iter().find_map(|s| s.iter().find(|t| t.name == *name)) {
            tags.push(tag.clone());
        }
    }
    tags
}
