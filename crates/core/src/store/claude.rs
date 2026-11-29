//! Claude Code sessions: one `.jsonl` per session under `<root>/projects/<encoded cwd>/`.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use anyhow::{Context, Result};
use chrono::Utc;
use uuid::Uuid;

use super::{
    lineage, one_line_truncated, paths, pick_tool, signature_of, snippet_excerpts, tool_line, BranchSnippet, Found, Hits,
    MessageFilters, MessageHit, MessagePreview, SearchFile, ToolPreview,
};
use crate::session::display::strip_ansi;
use crate::session::event::{Block, Event, MessageContent, UserBlock};
use crate::session::parse::{last_activity, parse_file, ParseOutcome};
use crate::session::render::{render_session, RenderedTurn};
use crate::session::summary::{summarize, SessionSummary};
use crate::session::{tree, Session};

/// Cached per-file parse result, invalidated by mtime: without it every poll re-parsed every session to pick up
/// the one that changed. Holds the summary before the copy-lineage stamp, and the uuids that stamp is made from.
struct CachedFile {
    mtime: SystemTime,
    summary: SessionSummary,
    uuids: lineage::SessionUuids,
    tools: HashMap<String, usize>,
}

/// Shared rather than copied on a hit: a poll would otherwise duplicate every session's uuid set.
fn discover_cache() -> &'static Mutex<HashMap<PathBuf, Arc<CachedFile>>> {
    static C: OnceLock<Mutex<HashMap<PathBuf, Arc<CachedFile>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn discover(root: &Path) -> Result<Found> {
    let projects = paths::projects_dir(root);
    let mut sessions = Vec::new();
    let mut warnings = Vec::new();
    let mut tool_totals: HashMap<String, usize> = HashMap::new();

    let read_dir = match fs::read_dir(&projects) {
        Ok(rd) => rd,
        // No projects directory is a root with no sessions yet.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Found::default()),
        Err(e) => {
            return Err(anyhow::anyhow!(
                "could not read {}: {}",
                projects.display(),
                e
            ));
        }
    };

    for entry in read_dir {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                warnings.push(format!("read_dir entry: {}", e));
                continue;
            }
        };
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let dir_name = match path.file_name().and_then(|s| s.to_str()) {
            Some(n) => n.to_string(),
            None => continue,
        };
        let fallback_label = paths::fallback_label(&dir_name);

        let inner = match fs::read_dir(&path) {
            Ok(rd) => rd,
            Err(e) => {
                warnings.push(format!("{}: {}", path.display(), e));
                continue;
            }
        };

        // Accumulate this directory's sessions so we can resolve copy-lineage
        // (which needs every session's uuids) before pushing them.
        let mut dir_summaries: Vec<SessionSummary> = Vec::new();
        let mut dir_files: Vec<Arc<CachedFile>> = Vec::new();

        for child in inner {
            let child = match child {
                Ok(c) => c,
                Err(_) => continue,
            };
            let child_path = child.path();
            if child_path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                continue;
            }
            let stem = match child_path.file_stem().and_then(|s| s.to_str()) {
                Some(s) => s,
                None => continue,
            };
            let id = match Uuid::parse_str(stem) {
                Ok(u) => u,
                Err(_) => continue, // skip non-UUID jsonl files
            };
            let mtime = child
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);

            // Reuse the cached parse when this file is unchanged (mtime match),
            // so a poll re-discover only re-parses the file(s) that actually grew.
            let cached = discover_cache()
                .lock()
                .unwrap()
                .get(&child_path)
                .filter(|c| c.mtime == mtime)
                .cloned();
            let file = match cached {
                Some(c) => c,
                None => match parse_file(&child_path) {
                    Ok(ParseOutcome { events, .. }) => {
                        let project_label = events
                            .iter()
                            .find_map(|e| e.cwd().map(paths::label_from_cwd))
                            .unwrap_or_else(|| fallback_label.clone());
                        let summary =
                            summarize(&events, id, child_path.clone(), project_label, mtime);
                        let su = lineage::SessionUuids {
                            id,
                            head: events.iter().find_map(|e| e.uuid()),
                            uuids: events.iter().filter_map(|e| e.uuid()).collect(),
                            forked: summary.forked_from.is_some(),
                        };
                        // Counted here, from the parse discovery already does, so tool: autocomplete costs no extra reading.
                        let tools = crate::session::summary::tool_call_counts(&events);
                        let file = Arc::new(CachedFile { mtime, summary, uuids: su, tools });
                        discover_cache().lock().unwrap().insert(child_path.clone(), file.clone());
                        file
                    }
                    Err(e) => {
                        warnings.push(format!("parse {}: {}", child_path.display(), e));
                        continue;
                    }
                },
            };
            for (name, n) in &file.tools {
                match tool_totals.get_mut(name) {
                    Some(total) => *total += n,
                    None => {
                        tool_totals.insert(name.clone(), *n);
                    }
                }
            }
            dir_summaries.push(file.summary.clone());
            dir_files.push(file);
        }

        // Stamp copy-lineage within this directory. `dir_summaries[i]` and `dir_uuids[i]` are the same session,
        // so a descendant's branch point in its ancestor is `dir_uuids[i].head`.
        let dir_uuids: Vec<&lineage::SessionUuids> = dir_files.iter().map(|f| &f.uuids).collect();
        let links = lineage::copy_lineage(&dir_uuids);
        for (i, summary) in dir_summaries.iter_mut().enumerate() {
            if let Some((ancestor_id, overlap)) = links.get(&summary.id) {
                summary.copied_from = Some(ancestor_id.to_string());
                summary.copied_overlap = Some(*overlap);
                summary.copied_from_message = dir_uuids[i].head.map(|h| h.to_string());
            }
        }
        sessions.extend(dir_summaries);
    }

    Ok(Found { sessions, warnings, tools: tool_totals })
}

/// Cheap activity probe: `(session id, last real-event time, awaiting_input)` for every session whose file was
/// modified within `recent_secs`, the only ones that could be running. Older files cost one stat each.
pub(super) fn scan_activity(root: &Path, recent_secs: u64) -> Vec<(Uuid, SystemTime, bool)> {
    let projects = paths::projects_dir(root);
    let now = SystemTime::now();
    let mut out = Vec::new();
    let read_dir = match fs::read_dir(&projects) {
        Ok(rd) => rd,
        Err(_) => return out,
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let inner = match fs::read_dir(&path) {
            Ok(rd) => rd,
            Err(_) => continue,
        };
        for child in inner.flatten() {
            let child_path = child.path();
            if child_path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                continue;
            }
            let stem = match child_path.file_stem().and_then(|s| s.to_str()) {
                Some(s) => s,
                None => continue,
            };
            let id = match Uuid::parse_str(stem) {
                Ok(u) => u,
                Err(_) => continue,
            };
            let mtime = match child.metadata().and_then(|m| m.modified()) {
                Ok(t) => t,
                Err(_) => continue,
            };
            // Only recently-touched files can be running; skip the rest (stat only).
            if now.duration_since(mtime).map(|d| d.as_secs()).unwrap_or(u64::MAX) > recent_secs {
                continue;
            }
            if let Some((ts, awaiting)) = last_activity(&child_path) {
                out.push((id, SystemTime::from(ts), awaiting));
            }
        }
    }
    out
}

/// Stat-walk `projects/*/*.jsonl` and hash `(path, mtime, size)` — a cheap probe to
/// detect any add/remove/modify across all sessions without parsing. Whole seconds would miss
/// claude's last lines of a turn when discovery ran earlier in the same second.
pub(super) fn signature(root: &Path) -> u64 {
    let projects = paths::projects_dir(root);
    let mut entries: Vec<(String, (u128, u64))> = Vec::new();
    if let Ok(read_dir) = fs::read_dir(&projects) {
        for entry in read_dir.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            if let Ok(inner) = fs::read_dir(&path) {
                for child in inner.flatten() {
                    let cp = child.path();
                    if cp.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                        continue;
                    }
                    let stat = child.metadata().ok().map(|m| {
                        let since = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                        (since.map_or(0, |d| d.as_nanos()), m.len())
                    });
                    entries.push((cp.to_string_lossy().into_owned(), stat.unwrap_or_default()));
                }
            }
        }
    }
    signature_of(entries)
}

/// One-line previews for specific message uuids in one session file, parsed once: those that resolve to a
/// non-empty text turn. Labels fork/copy branch points in the lineage tree.
pub(super) fn message_snippets(path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, String> {
    let mut out = HashMap::new();
    if wanted.is_empty() {
        return out;
    }
    let outcome = match parse_file(path) {
        Ok(o) => o,
        Err(_) => return out,
    };
    for ev in &outcome.events {
        let id = match ev.uuid() {
            Some(id) => id,
            None => continue,
        };
        if !wanted.contains(&id) || out.contains_key(&id) {
            continue;
        }
        if let Some(text) = preview_text(ev) {
            let line = one_line_truncated(&text, 60);
            if !line.is_empty() {
                out.insert(id, line);
            }
        }
    }
    out
}

/// [`message_snippets`] plus each message's timestamp — for views that show a
/// preview with its time without opening the session (the bookmark browser).
pub(super) fn message_previews(path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, MessagePreview> {
    let mut out = HashMap::new();
    if wanted.is_empty() {
        return out;
    }
    let outcome = match parse_file(path) {
        Ok(o) => o,
        Err(_) => return out,
    };
    for (i, ev) in outcome.events.iter().enumerate() {
        let Some(id) = ev.uuid() else { continue };
        if !wanted.contains(&id) || out.contains_key(&id) {
            continue;
        }
        if let Some((text, tool)) = preview_for_turn(&outcome.events, i) {
            let line = one_line_truncated(&text, 60);
            if !line.is_empty() {
                out.insert(id, MessagePreview { snippet: line, ts: ev.timestamp(), tool });
            }
        }
    }
    out
}

/// What a turn-level consumer needs from the reply anchored at `events[i]`: its texts, tool calls and first
/// thinking snippet. Walks over interleaved tool results and attachments, stopping at a real user prompt.
struct TurnScan {
    texts: Vec<String>,
    tools: Vec<ToolPreview>,
    thinking: Option<String>,
}

fn turn_scan(events: &[Event], i: usize) -> TurnScan {
    let mut scan = TurnScan { texts: Vec::new(), tools: Vec::new(), thinking: None };
    // A user head is its own single-event turn.
    if let Event::User(_) = &events[i] {
        if let Some(t) = preview_text(&events[i]) {
            scan.texts.push(t);
        }
        return scan;
    }
    if !matches!(events[i], Event::Assistant(_)) {
        return scan;
    }
    for ev in events[i..].iter() {
        match ev {
            Event::Assistant(a) => {
                for b in &a.message.content {
                    match b {
                        Block::Text { text } if !text.trim().is_empty() => {
                            scan.texts.push(strip_ansi(text).into_owned());
                        }
                        Block::ToolUse { name, input, .. } => scan.tools.push(ToolPreview {
                            name: name.clone(),
                            summary: crate::session::display::tool_input_summary(name, input),
                        }),
                        Block::Thinking { thinking: th, .. }
                            if scan.thinking.is_none() && !th.trim().is_empty() =>
                        {
                            scan.thinking = Some(th.trim().to_string());
                        }
                        _ => {}
                    }
                }
            }
            Event::User(u) => {
                let pure_result = matches!(
                    &u.message.content,
                    MessageContent::Blocks(bs)
                        if !bs.is_empty()
                            && bs.iter().all(|b| matches!(b, UserBlock::ToolResult { .. }))
                );
                if !pure_result {
                    break; // a real prompt ends the reply
                }
            }
            _ => {} // attachments/system interleave within a reply
        }
    }
    scan
}

/// Label for a turn with no matched text: first text, else thinking, else a tool call —
/// the one named by `prefer` (a `tool:` filter) when present, else the first.
fn preview_from_scan(scan: &TurnScan, prefer: Option<&str>) -> Option<(String, Option<ToolPreview>)> {
    if let Some(t) = scan.texts.first().or(scan.thinking.as_ref()) {
        return Some((t.clone(), None));
    }
    let call = pick_tool(&scan.tools, prefer)?;
    Some((tool_line(call), Some(call.clone())))
}

/// Preview for the REPLY anchored at `events[i]` — see [`turn_scan`].
fn preview_for_turn(events: &[Event], i: usize) -> Option<(String, Option<ToolPreview>)> {
    if let Some(t) = preview_text(&events[i]) {
        return Some((t, None));
    }
    preview_from_scan(&turn_scan(events, i), None)
}

/// A user line's text as its turn shows it: a peer message is its sender and body, never its preamble.
fn shown_text(s: &str) -> Cow<'_, str> {
    match crate::session::display::parse_peer_message(s) {
        Some(p) => Cow::Owned(format!("{}: {}", p.from, p.body)),
        None => strip_ansi(s),
    }
}

fn preview_text(ev: &Event) -> Option<String> {
    match ev {
        Event::User(u) => match &u.message.content {
            MessageContent::Text(t) => Some(shown_text(t).into_owned()),
            MessageContent::Blocks(bs) => bs.iter().find_map(|b| match b {
                UserBlock::Text { text } => Some(strip_ansi(text).into_owned()),
                _ => None,
            }),
        },
        Event::Assistant(a) => a.message.content.iter().find_map(|b| match b {
            Block::Text { text } => Some(strip_ansi(text).into_owned()),
            _ => None,
        }),
        _ => None,
    }
}

/// Labels for fork and copy points in this session, and whether its transcript shows each. A
/// point on a branch the session rewound away from still gets its label: the whole file is read.
pub(super) fn branch_snippets(path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, BranchSnippet> {
    let snippets = message_snippets(path, wanted);
    let mut on_path: HashSet<Uuid> = HashSet::new();
    if let Ok(session) = open_session(path.to_path_buf(), String::new()) {
        for turn in &render_session(&session).turns {
            if matches!(
                turn,
                RenderedTurn::User { .. }
                    | RenderedTurn::Assistant { .. }
                    | RenderedTurn::Command { .. }
                    | RenderedTurn::Interrupted { .. }
            ) {
                on_path.extend(turn.uuids().iter().filter_map(|u| Uuid::parse_str(u).ok()).filter(|u| wanted.contains(u)));
            }
        }
    }
    snippets
        .into_iter()
        .map(|(id, snippet)| (id, BranchSnippet { on_path: on_path.contains(&id), snippet }))
        .collect()
}

pub fn open_session(file_path: PathBuf, project_label: String) -> Result<Session> {
    let id = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .context("file stem is not a UUID")?;
    let mtime = fs::metadata(&file_path)
        .and_then(|m| m.modified())
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
    let outcome = parse_file(&file_path)?;
    let mut s = Session {
        project_label,
        id,
        file_path,
        events: outcome.events,
        leaf: None,
        mtime,
        bytes_read: outcome.bytes_read,
    };
    s.leaf = tree::resolve_leaf(&s.events);
    Ok(s)
}

/// Move a session file into the app trash (`<root>/.trash/claude-code-manager/`) with a `.trashinfo` sidecar naming
/// its original path and deletion time. The trash is outside `<root>/projects/`, so discovery never lists it.
pub fn trash_session(root: &Path, file_path: &Path) -> Result<PathBuf> {
    let trash_dir = root.join(".trash").join("claude-code-manager");
    fs::create_dir_all(&trash_dir).with_context(|| {
        format!("could not create trash dir {}", trash_dir.display())
    })?;

    let stem = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("session");
    // Uniquify with a unix-second suffix so re-deleting a restored file (or two
    // files with the same stem) never clobbers an existing trash entry.
    let ts = Utc::now().timestamp();
    let dest = trash_dir.join(format!("{}.{}.jsonl", stem, ts));

    // Same filesystem (both under <root>), so rename is atomic and cheap.
    fs::rename(file_path, &dest).with_context(|| {
        format!("could not move {} to trash", file_path.display())
    })?;

    let info = serde_json::json!({
        "original_path": file_path.to_string_lossy(),
        "deleted_at": Utc::now().to_rfc3339(),
    });
    let info_path = dest.with_extension("jsonl.trashinfo");
    fs::write(&info_path, info.to_string()).with_context(|| {
        format!("could not write trashinfo {}", info_path.display())
    })?;

    Ok(dest)
}

/// The sessions with at least one line containing `query`, case-insensitively. Reads every session file:
/// callers should debounce.
pub fn search_sessions(root: &Path, query: &str) -> Result<Vec<Uuid>> {
    use std::io::{BufRead, BufReader};

    let projects = paths::projects_dir(root);
    let query_lower = query.to_lowercase();
    let mut matches = Vec::new();

    let read_dir = fs::read_dir(&projects)?;
    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let inner = match fs::read_dir(&path) {
            Ok(rd) => rd,
            Err(_) => continue,
        };
        for child in inner.flatten() {
            let child_path = child.path();
            if child_path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                continue;
            }
            let stem = match child_path.file_stem().and_then(|s| s.to_str()) {
                Some(s) => s,
                None => continue,
            };
            let id = match Uuid::parse_str(stem) {
                Ok(u) => u,
                Err(_) => continue,
            };

            let file = match fs::File::open(&child_path) {
                Ok(f) => f,
                Err(_) => continue,
            };
            let reader = BufReader::new(file);
            let mut found = false;
            for line in reader.lines() {
                let Ok(line) = line else { continue };
                if line.to_lowercase().contains(&query_lower) {
                    found = true;
                    break;
                }
            }
            if found {
                matches.push(id);
            }
        }
    }

    Ok(matches)
}

/// Global find over one Claude session file; `false` once the page is full. Only conversation text matches, never
/// tool payloads or machinery, and a raw-line prefilter keeps JSON parsing to candidate lines.
pub(super) fn search_file(sf: &SearchFile, f: &MessageFilters, query_lower: &str, hits: &mut Hits<'_>) -> bool {
    use std::io::{BufRead, BufReader};
    // Restricted files (is:bookmarked) get a turn-aware walk: a bookmark stores the merged turn's head uuid, often
    // a textless thinking/tool line the line walk below would drop. Few sessions are bookmarked, so the parse is cheap.
    if let Some(us) = &sf.only_uuids {
        let Ok(outcome) = parse_file(&sf.path) else { return true };
        for (i, ev) in outcome.events.iter().enumerate() {
            let Some(id) = ev.uuid() else { continue };
            if ev.hidden_from_transcript() {
                continue; // nothing to open — the transcript never shows it
            }
            if !us.contains(&id) {
                continue;
            }
            let role = match ev {
                Event::User(_) => "user",
                Event::Assistant(_) => "assistant",
                _ => continue,
            };
            if let Some(want) = &f.role {
                if role != want {
                    continue;
                }
            }
            let ts = ev.timestamp().map(|d| d.timestamp());
            if let Some(after) = f.after {
                if ts.is_none_or(|x| x < after) {
                    continue;
                }
            }
            if let Some(before) = f.before {
                if ts.is_none_or(|x| x >= before) {
                    continue;
                }
            }
            let scan = turn_scan(&outcome.events, i);
            if let Some(tool) = &f.tool {
                if !scan.tools.iter().any(|t| t.name.eq_ignore_ascii_case(tool)) {
                    continue;
                }
            }
            if f.has_link
                && !scan.texts.iter().any(|t| t.contains("http://") || t.contains("https://"))
            {
                continue;
            }
            let matched = if query_lower.is_empty() {
                None
            } else if scan.texts.iter().any(|t| t.to_lowercase().contains(query_lower)) {
                // Join every text block: the excerpts and the ×N count
                // cover the whole turn, not just the first matching block.
                Some(scan.texts.join("\n"))
            } else {
                continue; // text query unsatisfied in this turn
            };
            let ((snippet, match_count), tool) = match matched {
                Some(t) => (snippet_excerpts(&t, query_lower), None),
                None => {
                    let (s, tool) = preview_from_scan(&scan, f.tool.as_deref())
                        .unwrap_or_else(|| ("(no text)".to_string(), None));
                    ((s, 0), tool)
                }
            };
            let hit = MessageHit {
                session_id: sf.session_id,
                uuid: Some(id),
                role: role.to_string(),
                ts,
                snippet,
                match_count,
                tool,
            };
            if !hits.push(hit) {
                return false;
            }
        }
        return true;
    }
    let Ok(file) = fs::File::open(&sf.path) else { return true };
    for line in BufReader::new(file).lines() {
        let Ok(line) = line else { continue };
        if !query_lower.is_empty() && !line.to_lowercase().contains(query_lower) {
            continue;
        }
        let Some(hit) = message_hit(&line, sf.session_id, query_lower, f) else { continue };
        if !hits.push(hit) {
            return false;
        }
    }
    true
}

/// Apply the per-message filters to one jsonl line.
fn message_hit(
    line: &str,
    session_id: Uuid,
    query_lower: &str,
    f: &MessageFilters,
) -> Option<MessageHit> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let t = v.get("type")?.as_str()?;
    if t != "user" && t != "assistant" {
        return None;
    }
    // Injected machinery reads as a user message but is never rendered, so a
    // hit on one cannot be opened: clicking it did nothing at all.
    if crate::session::event::raw_line_hidden_from_transcript(&v) {
        return None;
    }
    if let Some(role) = &f.role {
        if t != role {
            return None;
        }
    }
    let ts = v
        .get("timestamp")
        .and_then(|x| x.as_str())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.timestamp());
    if let Some(after) = f.after {
        if ts.is_none_or(|x| x < after) {
            return None;
        }
    }
    if let Some(before) = f.before {
        if ts.is_none_or(|x| x >= before) {
            return None;
        }
    }
    let content = v.pointer("/message/content")?;
    let mut texts: Vec<Cow<str>> = Vec::new();
    let mut calls: Vec<ToolPreview> = Vec::new();
    match content {
        serde_json::Value::String(s) => texts.push(shown_text(s)),
        serde_json::Value::Array(blocks) => {
            for b in blocks {
                match b.get("type").and_then(|x| x.as_str()) {
                    Some("text") => {
                        if let Some(tx) = b.get("text").and_then(|x| x.as_str()) {
                            texts.push(strip_ansi(tx));
                        }
                    }
                    Some("tool_use") => {
                        if let Some(n) = b.get("name").and_then(|x| x.as_str()) {
                            let input = b.get("input").cloned().unwrap_or_default();
                            calls.push(ToolPreview {
                                name: n.to_string(),
                                summary: crate::session::display::tool_input_summary(n, &input),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => return None,
    }
    if let Some(tool) = &f.tool {
        if !calls.iter().any(|c| c.name.eq_ignore_ascii_case(tool)) {
            return None;
        }
    }
    if f.has_link && !texts.iter().any(|tx| tx.contains("http://") || tx.contains("https://")) {
        return None;
    }
    // Join every text block: the excerpts and the ×N count cover the whole
    // message, not just the first matching block.
    let matched = if query_lower.is_empty() {
        texts.first().map(|tx| tx.to_string())
    } else if texts.iter().any(|tx| tx.to_lowercase().contains(query_lower)) {
        Some(texts.join("\n"))
    } else {
        None
    };
    let ((snippet, match_count), tool) = match matched {
        Some(tx) => (snippet_excerpts(&tx, query_lower), None),
        None if query_lower.is_empty() => {
            // `?`: nothing displayable and nothing required it.
            let call = pick_tool(&calls, f.tool.as_deref())?.clone();
            ((tool_line(&call), 0), Some(call))
        }
        None => return None, // text query not satisfied in conversation text
    };
    let uuid = v.get("uuid").and_then(|u| u.as_str()).and_then(|s| Uuid::parse_str(s).ok());
    Some(MessageHit { session_id, uuid, role: t.to_string(), ts, snippet, match_count, tool })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::paths::Roots;
    use crate::store::{search_messages, Discovery, ToolCount};

    /// Discovery of a Claude root on its own, through the same entry point the app uses.
    fn discover(root: &Path) -> Result<Discovery> {
        crate::store::discover(&Roots { claude: Some(root.to_path_buf()), agy: None })
    }

    /// claude writes a turn's last lines within the second its first ones landed in: a poll between them must
    /// still see the rest.
    #[test]
    fn signature_sees_a_write_within_the_same_second() {
        let root = std::env::temp_dir().join(format!("cm-sig-{}", std::process::id()));
        let dir = root.join("projects").join("-p");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("00000000-0000-0000-0000-00000000beef.jsonl");
        let second = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
        let write = |text: &str, at: std::time::Duration| {
            fs::write(&path, text).unwrap();
            fs::File::options().write(true).open(&path).unwrap().set_modified(second + at).unwrap();
            signature(&root)
        };
        let first = write("{}\n", std::time::Duration::from_millis(100));
        let later = write("{}\n{}\n", std::time::Duration::from_millis(700));
        assert_ne!(first, later, "a later write in the same second");
        let same_time = write("{}\n{}\n{}\n", std::time::Duration::from_millis(700));
        assert_ne!(later, same_time, "a longer file at the same mtime");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn search_matches_and_quotes_terminal_output_without_its_escapes() {
        let root = std::env::temp_dir().join(format!("cm-ansi-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let sid = Uuid::parse_str("00000000-0000-0000-0000-00000000adad").unwrap();
        let path = root.join(format!("{sid}.jsonl"));
        let uuid = "00000000-0000-0000-0000-0000000000a1";
        fs::write(
            &path,
            format!(
                "{}\n",
                format_args!(
                    r#"{{"type":"user","uuid":"{uuid}","timestamp":"2026-08-01T10:00:00Z","message":{{"role":"user","content":"<bash-stdout>\u001b[32mok passed\u001b[39m</bash-stdout><bash-stderr></bash-stderr>"}}}}"#
                ),
            ),
        )
        .unwrap();
        let files = [SearchFile { path: path.clone(), session_id: sid, only_uuids: None }];
        let (hits, _) = search_messages(
            &files,
            &MessageFilters { text: "ok passed".into(), limit: 10, ..Default::default() },
        );
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("ok passed"));
        assert!(!hits[0].snippet.contains('\u{1b}'), "{:?}", hits[0].snippet);

        // The bookmarked path builds its snippet from the parsed turn instead.
        let files = [SearchFile {
            path,
            session_id: sid,
            only_uuids: Some(vec![Uuid::parse_str(uuid).unwrap()]),
        }];
        let (hits, _) = search_messages(&files, &MessageFilters { limit: 10, ..Default::default() });
        assert_eq!(hits.len(), 1);
        assert!(!hits[0].snippet.contains('\u{1b}'), "{:?}", hits[0].snippet);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn search_never_returns_a_message_the_transcript_hides() {
        // Claude Code writes injected context (skill bodies, command echoes, caveats) as user lines flagged isMeta,
        // and the renderer drops them: a result pointing at one would scroll nowhere.
        let root = std::env::temp_dir().join(format!("cm-meta-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let sid = Uuid::parse_str("00000000-0000-0000-0000-00000000cccc").unwrap();
        let path = root.join(format!("{sid}.jsonl"));
        let meta_uuid = "00000000-0000-0000-0000-0000000000e1";
        fs::write(
            &path,
            format!(
                "{}\n{}\n",
                format_args!(
                    r#"{{"type":"user","uuid":"{meta_uuid}","isMeta":true,"timestamp":"2026-08-01T10:00:00Z","message":{{"role":"user","content":"needle inside a skill body"}}}}"#
                ),
                r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000e2","timestamp":"2026-08-01T10:01:00Z","message":{"role":"user","content":"needle you actually typed"}}"#,
            ),
        )
        .unwrap();
        let files = [SearchFile { path: path.clone(), session_id: sid, only_uuids: None }];

        let (hits, _) = search_messages(
            &files,
            &MessageFilters { text: "needle".into(), limit: 10, ..Default::default() },
        );
        assert_eq!(hits.len(), 1, "the isMeta line must not be offered");
        assert!(hits[0].snippet.contains("actually typed"));

        // Same rule on the uuid-restricted path (is:bookmarked), which parses
        // events instead of walking lines.
        let files = [SearchFile {
            path,
            session_id: sid,
            only_uuids: Some(vec![Uuid::parse_str(meta_uuid).unwrap()]),
        }];
        let (hits, _) = search_messages(&files, &MessageFilters { limit: 10, ..Default::default() });
        assert!(hits.is_empty(), "a bookmarked isMeta line is just as unopenable");

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn search_never_returns_slash_command_machinery() {
        // A slash command's own stdout is a user line WITHOUT isMeta, and the renderer drops it too: on a real
        // corpus these were 104 of 355 unreachable user results.
        let root = std::env::temp_dir().join(format!("cm-localcmd-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let sid = Uuid::parse_str("00000000-0000-0000-0000-00000000dddd").unwrap();
        let path = root.join(format!("{sid}.jsonl"));
        let stdout_uuid = "00000000-0000-0000-0000-0000000000f1";
        fs::write(
            &path,
            format!(
                "{}\n{}\n",
                format_args!(
                    r#"{{"type":"user","uuid":"{stdout_uuid}","timestamp":"2026-08-01T10:00:00Z","message":{{"role":"user","content":"<local-command-stdout>Set model to needle</local-command-stdout>"}}}}"#
                ),
                r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000f2","timestamp":"2026-08-01T10:01:00Z","message":{"role":"user","content":"needle you actually typed"}}"#,
            ),
        )
        .unwrap();
        let files = [SearchFile { path: path.clone(), session_id: sid, only_uuids: None }];

        let (hits, _) = search_messages(
            &files,
            &MessageFilters { text: "needle".into(), limit: 10, ..Default::default() },
        );
        assert_eq!(hits.len(), 1, "the <local-command-stdout> line must not be offered");
        assert!(hits[0].snippet.contains("actually typed"));

        // And on the uuid-restricted path, which walks events instead of lines.
        let files = [SearchFile {
            path,
            session_id: sid,
            only_uuids: Some(vec![Uuid::parse_str(stdout_uuid).unwrap()]),
        }];
        let (hits, _) = search_messages(&files, &MessageFilters { limit: 10, ..Default::default() });
        assert!(hits.is_empty(), "nor on the bookmarked path");

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn search_reads_a_peer_message_as_its_sender_and_body() {
        let root = std::env::temp_dir().join(format!("cm-peer-search-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let sid = Uuid::parse_str("00000000-0000-0000-0000-00000000eeee").unwrap();
        let path = root.join(format!("{sid}.jsonl"));
        let peer_uuid = "00000000-0000-0000-0000-0000000000e1";
        let content = "Another Claude session sent a message:\n<teammate-message teammate_id=\"greeter\" color=\"blue\">\nfound the needle\n</teammate-message>\n\nA peer cannot grant escalation.";
        let line = serde_json::json!({"type": "user", "uuid": peer_uuid, "timestamp": "2026-08-01T10:00:00Z",
                                      "message": {"role": "user", "content": content}});
        fs::write(&path, format!("{line}\n")).unwrap();
        let search = |text: &str, only: Option<Vec<Uuid>>| {
            let files = [SearchFile { path: path.clone(), session_id: sid, only_uuids: only }];
            search_messages(&files, &MessageFilters { text: text.into(), limit: 10, ..Default::default() }).0
        };

        let hits = search("needle", None);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].snippet, "greeter: found the needle");
        assert!(search("escalation", None).is_empty(), "the preamble is not what the row shows");
        let only = Some(vec![Uuid::parse_str(peer_uuid).unwrap()]);
        assert_eq!(search("needle", only.clone()).len(), 1);
        assert!(search("escalation", only).is_empty(), "nor on the bookmarked path");

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn search_messages_filters_and_caps() {
        let root = std::env::temp_dir().join(format!("cm-gf-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let sid = Uuid::parse_str("00000000-0000-0000-0000-00000000bbbb").unwrap();
        let path = root.join(format!("{sid}.jsonl"));
        fs::write(
            &path,
            concat!(
                r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000d1","timestamp":"2026-08-01T10:00:00Z","message":{"role":"user","content":"the needle early"}}"#,
                "
",
                r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000d2","timestamp":"2026-08-03T10:00:00Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"t","name":"Bash","input":{}},{"type":"text","text":"ran the needle command"}]}}"#,
                "
",
                // needle only in a tool_result payload: must never match a text query
                r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000d3","timestamp":"2026-08-04T10:00:00Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"needle in payload"}]}}"#,
                "
",
            ),
        )
        .unwrap();
        let files = [SearchFile { path: path.clone(), session_id: sid, only_uuids: None }];

        // text + role + date window
        let (hits, trunc) = search_messages(
            &files,
            &MessageFilters {
                text: "needle".into(),
                role: Some("assistant".into()),
                after: Some(1_785_000_000), // < 2026-08-03
                ..MessageFilters { limit: 10, ..Default::default() }
            },
        );
        assert!(!trunc);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].role, "assistant");
        assert!(hits[0].snippet.contains("needle"));

        // tool filter without text; cap at 1 reports truncated
        let (hits, trunc) = search_messages(
            &files,
            &MessageFilters { tool: Some("bash".into()), limit: 1, ..Default::default() },
        );
        assert!(trunc);
        assert_eq!(hits.len(), 1);

        // skip: the Load-more continuation pages through matches statelessly
        let (page2, _) = search_messages(
            &files,
            &MessageFilters { text: "needle".into(), limit: 1, skip: 1, ..Default::default() },
        );
        assert_eq!(page2.len(), 1);
        assert_eq!(page2[0].role, "assistant", "skip=1 lands on the second match");

        // uuid restriction (the is:bookmarked path)
        let only = vec![Uuid::parse_str("00000000-0000-0000-0000-0000000000d1").unwrap()];
        let files_b = [SearchFile { path, session_id: sid, only_uuids: Some(only) }];
        let (hits, _) = search_messages(&files_b, &MessageFilters { limit: 10, ..Default::default() });
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("early"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn bookmarked_search_resolves_a_textless_turn_head() {
        // is:bookmarked flows through only_uuids; a bookmark on a turn whose head line is a textless thinking/tool
        // line must still appear in results, which the line walk would silently drop.
        let root = std::env::temp_dir().join(format!("cm-bmsearch-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let sid = Uuid::parse_str("00000000-0000-0000-0000-00000000cccc").unwrap();
        let path = root.join(format!("{sid}.jsonl"));
        let body = [
            r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000f1","timestamp":"2026-08-15T10:00:00Z","message":{"role":"assistant","content":[{"type":"thinking","thinking":""}]}}"#,
            r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000f2","timestamp":"2026-08-15T10:00:01Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{}}]}}"#,
            r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000f3","timestamp":"2026-08-15T10:00:02Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#,
            r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000f4","timestamp":"2026-08-15T10:00:05Z","message":{"role":"assistant","content":[{"type":"text","text":"bookmark landed here"}]}}"#,
        ]
        .join("\n");
        fs::write(&path, body + "\n").unwrap();
        let head = Uuid::parse_str("00000000-0000-0000-0000-0000000000f1").unwrap();
        let files =
            [SearchFile { path, session_id: sid, only_uuids: Some(vec![head]) }];

        // No text query: the bookmark lists with the turn's text as snippet.
        let (hits, _) =
            search_messages(&files, &MessageFilters { limit: 10, ..Default::default() });
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].snippet, "bookmark landed here");

        // Text query matches the TURN's text, not just the head line.
        let (hits, _) = search_messages(
            &files,
            &MessageFilters { text: "landed".into(), limit: 10, ..Default::default() },
        );
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("landed"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn preview_resolves_a_textless_turn_head() {
        // A merged assistant turn's head is often a thinking/tool_use line, and the bookmark stores THAT uuid: the
        // preview must come from the run's later text line, never "(message not found)" for a real message.
        let root = std::env::temp_dir().join(format!("cm-prevhead-{}", std::process::id()));
        let proj = root.join("projects").join("-tmp-proj");
        fs::create_dir_all(&proj).unwrap();
        let path = proj.join("h.jsonl");
        let head = "00000000-0000-0000-0000-0000000000e1";
        // The real shape that broke: empty redacted thinking head, then
        // tool_use / tool_result / attachment interleaved, text arriving late.
        let body = [
            r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000e1","timestamp":"2026-08-15T10:00:00Z","message":{"role":"assistant","content":[{"type":"thinking","thinking":""}]}}"#,
            r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000e2","timestamp":"2026-08-15T10:00:01Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{}}]}}"#,
            r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000e3","timestamp":"2026-08-15T10:00:02Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#,
            r#"{"type":"attachment","uuid":"00000000-0000-0000-0000-0000000000e4","timestamp":"2026-08-15T10:00:02Z"}"#,
            r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000e5","timestamp":"2026-08-15T10:00:05Z","message":{"role":"assistant","content":[{"type":"text","text":"the actual reply text"}]}}"#,
            r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000e6","timestamp":"2026-08-15T10:01:00Z","message":{"role":"user","content":"next question"}}"#,
        ]
        .join("\n");
        fs::write(&path, body + "\n").unwrap();
        let wanted: std::collections::HashSet<Uuid> =
            [Uuid::parse_str(head).unwrap()].into_iter().collect();
        let got = message_previews(&path, &wanted);
        let p = got.get(&Uuid::parse_str(head).unwrap()).expect("resolves");
        assert_eq!(p.snippet, "the actual reply text");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn discovery_counts_tool_calls_across_sessions_but_not_subagents() {
        let root = std::env::temp_dir().join(format!("cm-toolcounts-{}", std::process::id()));
        let proj = root.join("projects").join("-tmp-proj");
        fs::create_dir_all(&proj).unwrap();
        let session = |uuid_tail: &str, tools: &[&str]| {
            let calls: Vec<String> = tools
                .iter()
                .enumerate()
                .map(|(i, t)| format!(r#"{{"type":"tool_use","id":"t{i}","name":"{t}","input":{{}}}}"#))
                .collect();
            [
                format!(r#"{{"type":"user","uuid":"00000000-0000-0000-0000-0000000001{uuid_tail}","timestamp":"2026-09-10T05:00:00Z","cwd":"/tmp/proj","message":{{"role":"user","content":"go"}}}}"#),
                format!(r#"{{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000002{uuid_tail}","parentUuid":"00000000-0000-0000-0000-0000000001{uuid_tail}","timestamp":"2026-09-10T05:00:01Z","message":{{"role":"assistant","content":[{}]}}}}"#, calls.join(",")),
            ]
            .join("\n")
                + "\n"
        };
        fs::write(proj.join("00000000-0000-0000-0000-00000000aa01.jsonl"), session("01", &["Bash", "Bash", "Read"])).unwrap();
        fs::write(proj.join("00000000-0000-0000-0000-00000000aa02.jsonl"), session("02", &["Bash", "mcp__x__y", "mcp__x__y", "mcp__x__y"])).unwrap();
        // A subagent transcript is not a session global find searches, so its calls don't count.
        fs::write(proj.join("agent-abc123.jsonl"), session("03", &["Bash", "Bash", "Bash", "Bash", "Bash"])).unwrap();

        let expected = vec![
            ToolCount { name: "Bash".into(), count: 3 },
            ToolCount { name: "mcp__x__y".into(), count: 3 },
            ToolCount { name: "Read".into(), count: 1 },
        ];
        assert_eq!(discover(&root).unwrap().tool_counts, expected, "most used first, ties by name");
        assert_eq!(discover(&root).unwrap().tool_counts, expected, "the same when served from the parse cache");
        fs::remove_dir_all(&root).ok();
    }

    /// A session whose only assistant line is two tool calls and no text.
    fn tool_only_session(tag: &str) -> (std::path::PathBuf, std::path::PathBuf, Uuid, Uuid) {
        let root = std::env::temp_dir().join(format!("cm-tool-{tag}-{}", std::process::id()));
        let proj = root.join("projects").join("-tmp-proj");
        fs::create_dir_all(&proj).unwrap();
        let sid = Uuid::parse_str("00000000-0000-0000-0000-00000000eeee").unwrap();
        let call = "00000000-0000-0000-0000-0000000000c1";
        let path = proj.join(format!("{sid}.jsonl"));
        let body = [
            r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000c0","timestamp":"2026-09-10T05:16:00Z","message":{"role":"user","content":"check the repo"}}"#,
            r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000c1","timestamp":"2026-09-10T05:18:00Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"src/a.ts"}},{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"git status","description":"Show status"}}]}}"#,
        ]
        .join("\n");
        fs::write(&path, body + "\n").unwrap();
        (root, path, sid, Uuid::parse_str(call).unwrap())
    }

    #[test]
    fn a_tool_filtered_hit_previews_the_call_it_matched() {
        let (root, path, sid, _) = tool_only_session("filter");
        let files = [SearchFile { path, session_id: sid, only_uuids: None }];
        let (hits, _) = search_messages(
            &files,
            &MessageFilters { tool: Some("bash".into()), limit: 10, ..Default::default() },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(
            hits[0].tool,
            Some(ToolPreview { name: "Bash".into(), summary: "git status".into() }),
            "the Bash call the filter asked for, not the Read before it"
        );
        assert_eq!(hits[0].snippet, "Bash: git status");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_bookmarked_tool_turn_previews_its_first_call() {
        let (root, path, sid, call) = tool_only_session("bm");
        let files = [SearchFile { path: path.clone(), session_id: sid, only_uuids: Some(vec![call]) }];
        let (hits, _) = search_messages(&files, &MessageFilters { limit: 10, ..Default::default() });
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].tool, Some(ToolPreview { name: "Read".into(), summary: "src/a.ts".into() }));

        // The bookmark browser's preview carries the same.
        let wanted: std::collections::HashSet<Uuid> = [call].into_iter().collect();
        let p = message_previews(&path, &wanted).remove(&call).expect("resolves");
        assert_eq!(p.tool, Some(ToolPreview { name: "Read".into(), summary: "src/a.ts".into() }));
        assert_eq!(p.snippet, "Read: src/a.ts");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_text_hit_carries_no_tool_preview() {
        let (root, path, sid, _) = tool_only_session("text");
        let files = [SearchFile { path, session_id: sid, only_uuids: None }];
        let (hits, _) = search_messages(
            &files,
            &MessageFilters { text: "repo".into(), limit: 10, ..Default::default() },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].tool, None);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn message_previews_carry_the_timestamp() {
        use std::collections::HashSet;
        let root = std::env::temp_dir().join(format!("cm-prev-{}", std::process::id()));
        let proj = root.join("projects").join("-tmp-proj");
        fs::create_dir_all(&proj).unwrap();
        let path = proj.join("p.jsonl");
        let u1 = "00000000-0000-0000-0000-0000000000b1";
        fs::write(
            &path,
            format!(
                concat!(
                    r#"{{"type":"user","uuid":"{u}","timestamp":"2026-08-05T10:00:00Z","message":{{"role":"user","content":"bookmark me"}}}}"#,
                    "\n",
                ),
                u = u1,
            ),
        )
        .unwrap();

        let wanted: HashSet<Uuid> = [Uuid::parse_str(u1).unwrap()].into_iter().collect();
        let got = message_previews(&path, &wanted);
        let p = got.get(&Uuid::parse_str(u1).unwrap()).unwrap();
        assert_eq!(p.snippet, "bookmark me");
        assert_eq!(p.ts.unwrap().timestamp(), 1_785_924_000);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn message_snippets_resolves_text_and_truncates() {
        use std::collections::HashSet;
        let root = std::env::temp_dir().join(format!("cm-snip-{}", std::process::id()));
        let proj = root.join("projects").join("-tmp-proj");
        fs::create_dir_all(&proj).unwrap();
        let path = proj.join("s.jsonl");
        let u1 = "00000000-0000-0000-0000-0000000000a1";
        let u2 = "00000000-0000-0000-0000-0000000000a2";
        fs::write(
            &path,
            {
                let long = "x ".repeat(80);
                format!(
                    concat!(
                        r#"{{"type":"user","uuid":"{u1}","message":{{"role":"user","content":"hello fork point here"}}}}"#,
                        "\n",
                        r#"{{"type":"user","uuid":"{u2}","message":{{"role":"user","content":"{long}"}}}}"#,
                        "\n",
                    ),
                    u1 = u1,
                    u2 = u2,
                    long = long,
                )
            },
        )
        .unwrap();

        let wanted: HashSet<Uuid> =
            [u1, u2].iter().map(|s| Uuid::parse_str(s).unwrap()).collect();
        let got = message_snippets(&path, &wanted);

        assert_eq!(
            got.get(&Uuid::parse_str(u1).unwrap()).map(String::as_str),
            Some("hello fork point here")
        );
        let long = got.get(&Uuid::parse_str(u2).unwrap()).unwrap();
        assert!(long.ends_with('…') && long.chars().count() == 60, "got: {long:?}");
        assert!(!got.contains_key(&Uuid::parse_str("00000000-0000-0000-0000-0000000000ff").unwrap()));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_fork_point_at_an_interrupt_marker_reads_as_shown() {
        use std::collections::HashSet;
        let root = std::env::temp_dir().join(format!("cm-snip-marker-{}", std::process::id()));
        let proj = root.join("projects").join("-tmp-proj");
        fs::create_dir_all(&proj).unwrap();
        let path = proj.join("00000000-0000-0000-0000-0000000000b0.jsonl");
        let (u1, u2) = ("00000000-0000-0000-0000-0000000000b1", "00000000-0000-0000-0000-0000000000b2");
        fs::write(
            &path,
            format!(
                "{}\n{}\n",
                format_args!(r#"{{"type":"user","uuid":"{u1}","parentUuid":null,"message":{{"role":"user","content":"go"}}}}"#),
                format_args!(
                    r#"{{"type":"user","uuid":"{u2}","parentUuid":"{u1}","message":{{"role":"user","content":[{{"type":"text","text":"[Request interrupted by user]"}}]}}}}"#
                ),
            ),
        )
        .unwrap();
        let wanted: HashSet<Uuid> = [Uuid::parse_str(u2).unwrap()].into_iter().collect();
        let got = branch_snippets(&path, &wanted);
        assert!(got[&Uuid::parse_str(u2).unwrap()].on_path, "{got:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn trash_moves_file_and_writes_info() {
        // Build a fake root with a project file.
        let root = std::env::temp_dir().join(format!("cm-trash-{}", std::process::id()));
        let proj = root.join("projects").join("-tmp-proj");
        fs::create_dir_all(&proj).unwrap();
        let id = "00000000-0000-0000-0000-0000000000aa";
        let src = proj.join(format!("{}.jsonl", id));
        fs::write(&src, "{\"type\":\"user\"}\n").unwrap();

        let dest = trash_session(&root, &src).unwrap();

        // Original gone, trashed file present under .trash/claude-code-manager.
        assert!(!src.exists(), "source should be moved");
        assert!(dest.exists(), "trashed file should exist");
        assert!(dest.starts_with(root.join(".trash").join("claude-code-manager")));

        // trashinfo sidecar records the original path.
        let info_path = dest.with_extension("jsonl.trashinfo");
        assert!(info_path.exists(), "trashinfo should exist");
        let info: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&info_path).unwrap()).unwrap();
        assert_eq!(
            info.get("original_path").and_then(|v| v.as_str()),
            Some(src.to_string_lossy().as_ref())
        );

        fs::remove_dir_all(&root).ok();
    }

    fn write_session(dir: &std::path::Path, session_id: &str, lines: &[String]) {
        use std::io::Write;
        let p = dir.join(format!("{session_id}.jsonl"));
        let mut f = fs::File::create(p).unwrap();
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
    }

    #[test]
    fn discover_sets_copied_from_via_shared_uuid() {
        let tmp = std::env::temp_dir().join(format!("cm-lineage-test-{}", std::process::id()));
        let proj = tmp.join("projects").join("-tmp-proj");
        fs::create_dir_all(&proj).unwrap();

        // SHARED message uuid present in BOTH sessions.
        let shared = "55555555-0000-0000-0000-000000000005";
        // A (origin): own head A1, then the shared message.
        let a_id = "11111111-1111-1111-1111-111111111111";
        let a1 = "aaaaaaaa-0000-0000-0000-000000000001";
        write_session(
            &proj,
            a_id,
            &[
                format!(r#"{{"type":"user","uuid":"{a1}","parentUuid":null,"isSidechain":false,"message":{{"role":"user","content":"a-first"}},"timestamp":"2026-06-17T00:00:00Z"}}"#),
                format!(r#"{{"type":"user","uuid":"{shared}","parentUuid":"{a1}","isSidechain":false,"message":{{"role":"user","content":"shared"}},"timestamp":"2026-06-17T00:01:00Z"}}"#),
            ],
        );
        // B (copy): head = the shared message (its fork point), then a new message.
        let b_id = "22222222-2222-2222-2222-222222222222";
        let b2 = "bbbbbbbb-0000-0000-0000-000000000002";
        write_session(
            &proj,
            b_id,
            &[
                format!(r#"{{"type":"user","uuid":"{shared}","parentUuid":null,"isSidechain":false,"message":{{"role":"user","content":"shared"}},"timestamp":"2026-06-17T00:02:00Z"}}"#),
                format!(r#"{{"type":"user","uuid":"{b2}","parentUuid":"{shared}","isSidechain":false,"message":{{"role":"user","content":"b-new"}},"timestamp":"2026-06-17T00:03:00Z"}}"#),
            ],
        );

        let disc = discover(&tmp).unwrap();
        let a = disc.sessions.iter().find(|s| s.id.to_string() == a_id).unwrap();
        let b = disc.sessions.iter().find(|s| s.id.to_string() == b_id).unwrap();

        assert_eq!(b.copied_from.as_deref(), Some(a_id), "B should be copied from A");
        assert_eq!(b.copied_overlap, Some(1), "one shared message");
        assert_eq!(a.copied_from, None, "A is the origin");

        // B's branch point in A = B's head (its first message = the shared root).
        assert_eq!(b.copied_from_message.as_deref(), Some(shared), "B's branch point is its head");
        assert_eq!(a.copied_from_message, None);

        let cached = discover(&tmp).unwrap();
        let b = cached.sessions.iter().find(|s| s.id.to_string() == b_id).unwrap();
        assert_eq!((b.copied_from.as_deref(), b.copied_overlap), (Some(a_id), Some(1)), "the same when served from the parse cache");

        fs::remove_dir_all(&tmp).ok();
    }
}
