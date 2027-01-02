//! A window's edit written onto the stored meta. Each window edits its own copy and sends the result (`next`) with the
//! copy it started from (`base`); only what differs between the two is written, field by field, so a window whose copy
//! is stale never reverts what another window saved meanwhile.

use std::collections::{BTreeMap, BTreeSet};

use ccm_domain::backend::meta::{MetaDoc, SessionMeta, TagDef};

/// `next` written onto `current`: exactly `next` (normalized) when the window's copy was current, so a reorder
/// survives; otherwise each field the window changed, with lists merged as set deltas.
pub fn merged(current: MetaDoc, base: &MetaDoc, next: MetaDoc) -> MetaDoc {
    if current == *base {
        return normalized(next);
    }
    let ids: BTreeSet<String> = current.sessions.keys().chain(base.sessions.keys()).chain(next.sessions.keys()).cloned().collect();
    let (mut current_sessions, mut next_sessions) = (current.sessions, next.sessions);
    let empty = SessionMeta::default();
    let sessions = ids
        .into_iter()
        .map(|id| {
            let c = current_sessions.remove(&id).unwrap_or_default();
            let n = next_sessions.remove(&id).unwrap_or_default();
            let b = base.sessions.get(&id).unwrap_or(&empty);
            let entry = SessionMeta {
                promoted: picked(c.promoted, &b.promoted, n.promoted),
                alias: picked(c.alias, &b.alias, n.alias),
                tags: merged_list(c.tags, &b.tags, n.tags),
                note: picked(c.note, &b.note, n.note),
                bookmarks: merged_list(c.bookmarks, &b.bookmarks, n.bookmarks),
                mode: picked(c.mode, &b.mode, n.mode),
                closed_asks: merged_list(c.closed_asks, &b.closed_asks, n.closed_asks),
                archived_at_ms: picked(c.archived_at_ms, &b.archived_at_ms, n.archived_at_ms),
            };
            (id, entry)
        })
        .collect();
    let tags = with_used_registered(merged_tags(&current.tags, &base.tags, &next.tags), &sessions, [&next.tags, &current.tags]);
    normalized(MetaDoc { version: next.version, tags, sessions })
}

/// What the store keeps of a document: an alias or note that is only whitespace is none, and an entry left with
/// nothing is dropped. A non-blank alias is kept exactly as typed.
pub fn normalized(mut doc: MetaDoc) -> MetaDoc {
    for entry in doc.sessions.values_mut() {
        for text in [&mut entry.alias, &mut entry.note] {
            if text.as_deref().is_some_and(|t| t.trim().is_empty()) {
                *text = None;
            }
        }
    }
    doc.sessions.retain(|_, e| *e != SessionMeta::default());
    doc
}

fn picked<T: PartialEq>(current: T, base: &T, next: T) -> T {
    if next != *base { next } else { current }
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

/// The registry in the window's order, merged field by field: what the window changed in a tag wins and the rest keeps
/// its stored value. Tags it left alone are gone if another window removed them; tags another window added follow.
fn merged_tags(current: &[TagDef], base: &[TagDef], next: &[TagDef]) -> Vec<TagDef> {
    let find = |tags: &[TagDef], name: &str| tags.iter().find(|t| t.name == name).cloned();
    let mut out = Vec::with_capacity(next.len());
    for tag in next {
        let merged = match (find(base, &tag.name), find(current, &tag.name)) {
            (Some(b), Some(c)) => Some(TagDef {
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
fn with_used_registered(mut tags: Vec<TagDef>, sessions: &BTreeMap<String, SessionMeta>, sources: [&[TagDef]; 2]) -> Vec<TagDef> {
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
