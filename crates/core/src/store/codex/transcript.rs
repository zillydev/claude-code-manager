//! A Codex rollout as the transcript the app shows: `read`'s turns as rendered turns, each carrying the rollout item
//! ids it shows, and a fork's history read from its parent's rollout above its own turns. Find and previews read the
//! same render.

use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::meta::meta_of;
use super::previews::Previews;
use super::results;
use super::read::{read_with_previews, Reading};
use super::{archived_dir, home_of, index, rollout_id, HistoryBase};
use crate::image_file::read_image_file;
use crate::session::reader::tool::call_summary;
use crate::session::reader::{Kind, Part};
use crate::session::render::{
    EffortUsage, ModelUsage, RenderedBlock, RenderedSession, RenderedTurn, SessionStats, StepMeta, TokenBreakdown, ToolCallResult,
};
use crate::store::{turn_find, BranchSnippet, Hits, MessageFilters, MessagePreview, Provider, SearchFile};

/// A fork's parent's own parent, and so on, is read at most this far up.
const MAX_ANCESTORS: usize = 8;

/// The rollout at `path`, with a fork's history above its own turns. `load_images` reads prompt attachments and tool
/// previews from the rollout or local files. Find and message previews leave it off.
pub fn open(path: &Path, project_label: String, load_images: bool) -> Result<RenderedSession> {
    let mut previews = load_images.then(Previews::default);
    let reading = read_with_previews(path, u64::MAX, previews.as_mut())?;
    let mut turns = Vec::new();
    if let Some(base) = &reading.meta.history_base {
        history(home_of(path).as_deref(), base, load_images, 0, &mut turns);
    }
    let own = turns_of(&reading, previews);
    let event_count = own.len();
    turns.extend(own);
    let doc = &reading.doc;
    Ok(RenderedSession {
        project_label,
        id: doc.session_id.clone(),
        source_path: path.display().to_string(),
        title: doc.title.clone(),
        latest_prompt: latest_prompt(&reading),
        event_count,
        stats: stats(&reading),
        turns,
        provider: Provider::Codex,
    })
}

/// What a fork at `path` takes from its parent's turns below `base`, while the parent's rollout is on disk.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ForkBase {
    /// The head uuid of the last turn it gives the fork, the same in the parent's transcript as in the fork's.
    pub boundary: Option<String>,
    /// The model and effort the last reply among those turns ran on, which a fork with no turns of its own runs on.
    pub ran: Option<(String, Option<String>)>,
}

pub fn fork_base(path: &Path, base: &HistoryBase) -> Option<ForkBase> {
    let mut turns = Vec::new();
    if !history(home_of(path).as_deref(), base, false, 0, &mut turns) {
        return None;
    }
    let ran = turns.iter().rev().find_map(|t| match t {
        RenderedTurn::Assistant { model: Some(model), effort, .. } => Some((model.clone(), effort.clone())),
        _ => None,
    });
    Some(ForkBase { boundary: turns.last().and_then(|t| t.uuids().first().cloned()), ran })
}

/// Appends the parent's turns below `base` (and, for a parent that is a fork itself, its history first); `false` when
/// the parent's rollout is not on disk.
fn history(home: Option<&Path>, base: &HistoryBase, load_images: bool, depth: usize, out: &mut Vec<RenderedTurn>) -> bool {
    let Some(path) = home.and_then(|h| find_rollout(h, &base.thread)) else {
        return false;
    };
    let mut previews = load_images.then(Previews::default);
    let Ok(parent) = read_with_previews(&path, base.end_ordinal, previews.as_mut()) else {
        return false;
    };
    if let Some(up) = parent.meta.history_base.as_ref().filter(|_| depth < MAX_ANCESTORS) {
        history(home, up, load_images, depth + 1, out);
    }
    out.extend(turns_of(&parent, previews));
    true
}

/// The rollout of thread `id` under a Codex home: listed in `sessions/`, or moved to `archived_sessions/`.
pub fn find_rollout(home: &Path, id: &str) -> Option<PathBuf> {
    // A listed path can go between the walk and this read: archived, it is in `archived_sessions/` now.
    if let Some(r) = index(home).get(id).filter(|r| r.path.exists()) {
        return Some(r.path.clone());
    }
    let archived = std::fs::read_dir(archived_dir(home)).ok()?;
    archived.flatten().map(|e| e.path()).find(|p| rollout_id(p).is_some_and(|u| u.to_string() == id))
}

fn turns_of(r: &Reading, mut previews: Option<Previews>) -> Vec<RenderedTurn> {
    let mut out = Vec::with_capacity(r.doc.turns.len());
    for (i, (t, info)) in r.doc.turns.iter().zip(&r.turns).enumerate() {
        // A second reply part in one Codex turn has no id of its own: its first item names it.
        let uuid = t.uuids.first().or(info.items.first()).cloned().unwrap_or_else(|| format!("{}#{}", info.codex_turn, t.n));
        let uuids: Vec<String> = std::iter::once(uuid.clone()).chain(info.items.iter().filter(|id| **id != uuid).cloned()).collect();
        match t.kind {
            Kind::Assistant => {
                let mut blocks = Vec::new();
                let mut block_times = Vec::new();
                for (k, p) in t.parts.iter().enumerate() {
                    if let Some(b) = block(p, r, previews.as_mut()) {
                        blocks.push(b);
                        block_times.push(info.part_times.get(k).copied().flatten().or(t.ts));
                    }
                }
                out.push(RenderedTurn::Assistant {
                    timestamp: t.ts,
                    model: info.model.clone(),
                    effort: info.effort.clone(),
                    fast: info.fast,
                    blocks,
                    edit_uuid: uuid.clone(),
                    // `thread/fork`'s `lastTurnId`, on the reply ending a Codex turn that ended; empty offers no fork.
                    fork_uuid: if info.forks_here { info.codex_turn.clone() } else { String::new() },
                    uuid,
                    edit_index: i,
                    fork_index: i,
                    uuids,
                    message_ids: Vec::new(),
                    context_tokens: info.context,
                    step_meta: StepMeta::default(),
                    block_times,
                    editable: false,
                });
            }
            _ => out.push(RenderedTurn::User {
                timestamp: t.ts,
                text: texts(&t.parts),
                images: previews.as_mut().and_then(|p| p.prompts.remove(&uuid)).unwrap_or_default(),
                edit_uuid: uuid.clone(),
                // A prompt names no Codex turn that `thread/fork` could keep.
                fork_uuid: String::new(),
                uuid,
                edit_index: i,
                fork_index: i,
                uuids,
                sent_as: None,
                merged_uuids: Vec::new(),
                editable: false,
            }),
        }
        if info.interrupted {
            let marker = format!("{}#stopped", info.codex_turn);
            out.push(RenderedTurn::Interrupted { timestamp: t.ts, uuids: vec![marker], text: "[stopped]".to_string() });
        }
    }
    out
}

fn texts(parts: &[Part]) -> String {
    let texts: Vec<&str> = parts.iter().filter_map(|p| if let Part::Text(t) = p { Some(t.as_str()) } else { None }).collect();
    texts.join("\n")
}

fn block(part: &Part, reading: &Reading, previews: Option<&mut Previews>) -> Option<RenderedBlock> {
    Some(match part {
        Part::Text(text) => RenderedBlock::Text { text: text.clone() },
        Part::Note(text) => RenderedBlock::ThinkingSummary { text: text.clone() },
        Part::Call(c) => {
            let viewing = previews.is_some() && matches!(c.name.as_str(), "view_image" | "image_generation");
            let code = reading.calls.get(&c.id).and_then(|info| info.exit_code);
            let images = previews.and_then(|p| p.by_id.remove(&c.id)).unwrap_or_else(|| {
                if viewing {
                    c.input.get("path").and_then(|v| v.as_str()).and_then(|p| read_image_file(p).ok()).into_iter().collect()
                } else {
                    Vec::new()
                }
            });
            let context_tokens = reading.calls.get(&c.id).and_then(|info| info.context_tokens);
            RenderedBlock::ToolCall {
                id: c.id.clone(),
                name: c.name.clone(),
                input_summary: call_summary(&c.name, &c.input),
                input_full: c.input.clone(),
                result: c.result.as_ref().map(|r| ToolCallResult {
                    text: if viewing && !r.is_error && images.is_empty() && r.text.is_empty() {
                        "Image unavailable".into()
                    } else {
                        results::display(r.text.clone(), r.is_error, code, !images.is_empty() || r.images > 0)
                    },
                    is_error: r.is_error,
                    images,
                    file_changes: None,
                }),
                context_tokens,
            }
        }
        Part::Image => return None,
    })
}

fn latest_prompt(r: &Reading) -> Option<String> {
    r.doc.turns.iter().rev().filter(|t| t.kind == Kind::User).map(|t| texts(&t.parts)).find(|t| !t.trim().is_empty())
}

/// The rollout's own figures: a fork's history counts in its parent.
fn stats(r: &Reading) -> SessionStats {
    let mut tokens = TokenBreakdown { input: 0, output: 0, cache_creation: 0, cache_read: 0 };
    let mut models: Vec<ModelUsage> = Vec::new();
    let mut span: Option<(DateTime<Utc>, DateTime<Utc>)> = None;
    for (t, info) in r.doc.turns.iter().zip(&r.turns) {
        if let Some(ts) = t.ts {
            span = Some(span.map_or((ts, ts), |(first, last)| (first.min(ts), last.max(ts))));
        }
        if let Some(u) = info.usage {
            let [input, output, cache_write, cache_read] = u.columns();
            tokens.input += input;
            tokens.output += output;
            tokens.cache_creation += cache_write;
            tokens.cache_read += cache_read;
        }
        let (Kind::Assistant, Some(model)) = (t.kind, &info.model) else {
            continue;
        };
        let at = models.iter().position(|m| &m.model == model).unwrap_or_else(|| {
            models.push(ModelUsage { model: model.clone(), turn_count: 0, efforts: Vec::new() });
            models.len() - 1
        });
        models[at].turn_count += 1;
        if let Some(effort) = &info.effort {
            match models[at].efforts.iter_mut().find(|e| &e.effort == effort) {
                Some(e) => e.turn_count += 1,
                None => models[at].efforts.push(EffortUsage { effort: effort.clone(), turn_count: 1 }),
            }
        }
    }
    if let (Some((first, _)), Some(last)) = (span, r.last_at) {
        span = Some((first, last.max(first)));
    }
    for m in &mut models {
        m.efforts.sort_by(|a, b| b.turn_count.cmp(&a.turn_count).then_with(|| a.effort.cmp(&b.effort)));
    }
    models.sort_by_key(|m| std::cmp::Reverse(m.turn_count));
    SessionStats::from_totals(r.meta.cwd.clone(), r.meta.branch.clone(), span, models, tokens, r.context)
        .with_cli_version(r.meta.version.clone())
}

/// Global find over a rollout's turns, a fork's history included, as `open` draws them; `false` once the page is full.
pub(crate) fn search(sf: &SearchFile, f: &MessageFilters, query_lower: &str, hits: &mut Hits<'_>) -> bool {
    // JSON escapes these, so a query holding one never appears verbatim in the file.
    let prefilter = !query_lower.is_empty() && !query_lower.chars().any(|c| c == '"' || c == '\\' || c.is_control());
    if prefilter && !std::iter::once(sf.path.clone()).chain(ancestry(&sf.path)).any(|p| holds(&p, query_lower)) {
        return true;
    }
    let Ok(rendered) = open(&sf.path, String::new(), false) else {
        return true;
    };
    turn_find::search(sf.session_id, &rendered.turns, sf.only_uuids.as_deref(), f, query_lower, hits)
}

/// Whether the file at `path` holds `query_lower`, any case.
fn holds(path: &Path, query_lower: &str) -> bool {
    std::fs::read(path).is_ok_and(|b| String::from_utf8_lossy(&b).to_lowercase().contains(query_lower))
}

/// The rollouts a fork's history is read from, its parent first: each one's first line names the next.
fn ancestry(path: &Path) -> Vec<PathBuf> {
    let home = home_of(path);
    let mut out: Vec<PathBuf> = Vec::new();
    let mut at = path.to_path_buf();
    while out.len() < MAX_ANCESTORS {
        let Some(base) = history_base(&at) else { break };
        let Some(parent) = home.as_deref().and_then(|h| find_rollout(h, &base.thread)) else { break };
        out.push(parent.clone());
        at = parent;
    }
    out
}

/// The history a rollout's `session_meta` names, read from its first line alone.
fn history_base(path: &Path) -> Option<HistoryBase> {
    let mut line = Vec::new();
    std::io::BufReader::new(std::fs::File::open(path).ok()?).read_until(b'\n', &mut line).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&line).ok()?;
    meta_of(v.get("payload")?).history_base
}

/// Previews of the turns holding `wanted`, a fork's history included.
pub(crate) fn previews(path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, (MessagePreview, bool)> {
    match open(path, String::new(), false) {
        Ok(r) => turn_find::previews(&r.turns, wanted),
        Err(_) => HashMap::new(),
    }
}

pub(crate) fn branch_snippets(path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, BranchSnippet> {
    let found = previews(path, wanted).into_iter();
    found.map(|(uuid, (p, on_path))| (uuid, BranchSnippet { snippet: p.snippet, on_path })).collect()
}
