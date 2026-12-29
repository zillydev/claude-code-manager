//! Claude Code discovery: every `<root>/projects/<encoded cwd>/<uuid>.jsonl` as a summary, parsed only when the
//! cache has no entry for the file as it is now.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use uuid::Uuid;

use super::discover_cache::{CachedFile, Inner, Stamp};
use super::lineage::{self, SessionUuids};
use super::{par, paths};
use super::Found;
use crate::session::parse::{parse_file, ParseOutcome};
use crate::session::summary::{derived_fork, summarize, tool_call_counts, SessionSummary};

/// Parses at most this many files at once on a cold start: the largest are near 100 MB, and so is each one's parse.
const PARSE_WORKERS: usize = 4;

/// A session file the cache had no entry for.
struct Miss {
    path: PathBuf,
    id: Uuid,
    stamp: Stamp,
    fallback_label: Arc<str>,
}

enum Slot {
    Ready(Arc<CachedFile>),
    /// Index into the walk's misses.
    Miss(usize),
}

/// One step of the walk, in the order it was taken, so warnings come out in the same order whatever was cached.
struct Dir {
    warning: Option<String>,
    slots: Vec<Slot>,
}

pub(super) fn discover(root: &Path, cache: &mut Inner) -> Result<Found> {
    let projects = paths::projects_dir(root);
    let read_dir = match fs::read_dir(&projects) {
        Ok(rd) => rd,
        // No projects directory is a root with no sessions yet.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Found::default()),
        Err(e) => return Err(anyhow::anyhow!("could not read {}: {}", projects.display(), e)),
    };
    cache.load(&projects);

    let mut walk: Vec<Dir> = Vec::new();
    let mut misses: Vec<Miss> = Vec::new();
    let mut unread: HashSet<PathBuf> = HashSet::new();
    for entry in read_dir {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                walk.push(Dir { warning: Some(format!("read_dir entry: {}", e)), slots: Vec::new() });
                continue;
            }
        };
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(dir_name) = path.file_name().and_then(|s| s.to_str()) else { continue };
        let fallback_label: Arc<str> = paths::fallback_label(dir_name).into();
        let inner = match fs::read_dir(&path) {
            Ok(rd) => rd,
            Err(e) => {
                walk.push(Dir { warning: Some(format!("{}: {}", path.display(), e)), slots: Vec::new() });
                unread.insert(path);
                continue;
            }
        };
        let mut slots = Vec::new();
        for child in inner.flatten() {
            let child_path = child.path();
            if child_path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(id) = child_path.file_stem().and_then(|s| s.to_str()).and_then(|s| Uuid::parse_str(s).ok()) else {
                continue; // skip non-UUID jsonl files
            };
            // Stamped before the parse: a file that grows meanwhile is parsed again by the next discover. A symlinked
            // session is stamped by what it points to, which is what grows.
            let stamp = fs::metadata(&child_path).map_or(Stamp { len: 0, mtime: std::time::UNIX_EPOCH }, |m| Stamp::of(&m));
            match cache.hit(&child_path, stamp) {
                Some(file) => slots.push(Slot::Ready(file)),
                None => {
                    slots.push(Slot::Miss(misses.len()));
                    misses.push(Miss { path: child_path, id, stamp, fallback_label: fallback_label.clone() });
                }
            }
        }
        walk.push(Dir { warning: None, slots });
    }

    cache.stats.parsed += misses.len();
    let parsed: Vec<Result<Arc<CachedFile>, String>> = par::map(&misses, PARSE_WORKERS, parse)
        .into_iter()
        .zip(&misses)
        .map(|(result, miss)| {
            let file = Arc::new(result?);
            cache.put(miss.path.clone(), file.clone());
            Ok(file)
        })
        .collect();

    let mut found = Found::default();
    let mut served: HashSet<PathBuf> = HashSet::new();
    for dir in walk {
        found.warnings.extend(dir.warning);
        // Accumulate this directory's sessions so copy-lineage (which needs every session's uuids) is resolved first.
        let mut files: Vec<Arc<CachedFile>> = Vec::new();
        for slot in dir.slots {
            let file = match slot {
                Slot::Ready(file) => file,
                Slot::Miss(i) => match &parsed[i] {
                    Ok(file) => file.clone(),
                    Err(warning) => {
                        found.warnings.push(warning.clone());
                        continue;
                    }
                },
            };
            for (name, n) in &file.tools {
                match found.tools.get_mut(name) {
                    Some(total) => *total += n,
                    None => {
                        found.tools.insert(name.clone(), *n);
                    }
                }
            }
            served.insert(file.summary.file_path.clone());
            files.push(file);
        }
        stamp_lineage(&files, &mut found);
    }
    cache.prune(&projects, &served, &unread);
    Ok(found)
}

/// Pushes the directory's summaries with lineage that needs other sessions stamped: a copy's branch point in its
/// ancestor is its own head, and a `--fork-session` fork's is the last message it shares with its parent.
fn stamp_lineage(files: &[Arc<CachedFile>], found: &mut Found) {
    let uuids: Vec<&SessionUuids> = files.iter().map(|f| &f.uuids).collect();
    let links: HashMap<Uuid, (Uuid, usize)> = lineage::copy_lineage(&uuids);
    let by_id: HashMap<Uuid, &SessionUuids> = uuids.iter().map(|u| (u.id, *u)).collect();
    for file in files {
        let mut summary = file.summary.clone();
        let derived = file.uuids.derived.as_ref().filter(|d| !inherited(d, &summary, &by_id));
        if let Some((d, parent)) = derived.map(|d| (d, by_id.get(&d.parent).copied())).filter(|(d, p)| d.links_to(*p)) {
            let branch = parent.and_then(|p| d.branch(p));
            summary.forked_from = Some(d.parent.to_string());
            // The fork kept the parent's uuid for that message, so it is the fork's boundary too.
            summary.forked_from_message = branch.map(|(at, _)| at.to_string());
            summary.fork_boundary = summary.forked_from_message.clone();
            summary.fork_label = branch.and_then(|(_, label)| label.map(str::to_owned));
        } else if let Some((ancestor_id, overlap)) = links.get(&file.uuids.id) {
            summary.copied_from = Some(ancestor_id.to_string());
            summary.copied_overlap = Some(*overlap);
            summary.copied_from_message = file.uuids.head.map(|h| h.to_string());
        }
        found.sessions.push(summary);
    }
}

/// Whether a fork's `derived-from` line came with lines a stamped (ccm) fork copied, in which case the stamp names
/// its parent. A ccm fork copies its source's line byte for byte, so the stamped source's own line names the same
/// parent; a `--fork-session` fork writes a line of its own over any stamp it copied.
fn inherited(d: &lineage::DerivedFork, summary: &SessionSummary, by_id: &HashMap<Uuid, &SessionUuids>) -> bool {
    let Some(stamped) = summary.forked_from.as_deref().and_then(|s| Uuid::parse_str(s).ok()) else { return false };
    stamped == d.parent || by_id.get(&stamped).and_then(|s| s.derived.as_ref()).is_some_and(|s| s.parent == d.parent)
}

fn parse(miss: &Miss) -> Result<CachedFile, String> {
    let ParseOutcome { events, .. } =
        parse_file(&miss.path).map_err(|e| format!("parse {}: {}", miss.path.display(), e))?;
    let project_label = events
        .iter()
        .find_map(|e| e.cwd().map(paths::label_from_cwd))
        .unwrap_or_else(|| miss.fallback_label.to_string());
    let summary = summarize(&events, miss.id, miss.path.clone(), project_label, miss.stamp.mtime);
    let head = events.iter().find_map(|e| e.uuid());
    let derived = derived_fork(&events, miss.id);
    let forked = SessionUuids::names_parent(summary.forked_from.is_some(), derived.as_ref());
    let mut uuids = SessionUuids::new(miss.id, head, events.iter().filter_map(|e| e.uuid()), forked);
    uuids.derived = derived;
    // Counted here, from the parse discovery already does, so tool: autocomplete costs no extra reading.
    let tools = tool_call_counts(&events);
    Ok(CachedFile { stamp: miss.stamp, summary, uuids, tools })
}

#[cfg(test)]
mod tests;
