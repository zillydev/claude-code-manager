//! Codex sessions as sidebar rows: one per rollout under `sessions/` that no thread spawned. An archived rollout
//! (`archived_sessions/`) is not listed, and a spawned agent is opened from its parent's `spawn_agent` call.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use anyhow::Result;

use super::read::read;
use super::transcript::{find_rollout, fork_base, ForkBase};
use super::{home_of, index, titles, HistoryBase, Rollout};
use crate::session::reader::tool::question_text;
use crate::session::reader::{Kind, Part, Turn};
use crate::session::summary::{truncate_title, SessionSummary};
use crate::store::{par, paths, ActivitySample, Found, Provider};

const FACT_WORKERS: usize = 4;

/// A rollout's length and modification time: what its cached [`Facts`] are valid for.
type Sig = Option<(SystemTime, u64)>;

fn sig(path: &Path) -> Sig {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// What a row needs of one rollout.
#[derive(Debug, Default)]
struct Facts {
    id: String,
    cwd: Option<String>,
    branch: Option<String>,
    /// Its name in `session_index.jsonl` when it was read, else its first prompt's first line.
    title: String,
    latest_prompt: Option<String>,
    last_event_at: Option<SystemTime>,
    awaiting_input: bool,
    open_asks: Vec<String>,
    context: u64,
    /// The last reply's model and effort, from its Codex turn's `turn_context`.
    model: Option<String>,
    effort: Option<String>,
    forked_from: Option<String>,
    /// A fork's history in its parent.
    history_base: Option<HistoryBase>,
    tools: HashMap<String, usize>,
    warning: Option<String>,
}

fn load_facts(path: &Path) -> Facts {
    let r = match read(path) {
        Ok(r) => r,
        Err(e) => return Facts { warning: Some(format!("{e:#}")), ..Facts::default() },
    };
    let mut tools: HashMap<String, usize> = HashMap::new();
    for call in r.doc.turns.iter().flat_map(|t| t.calls()) {
        *tools.entry(call.name.clone()).or_insert(0) += 1;
    }
    let ran = r.turns.iter().rev().find_map(|t| Some((t.record.model.clone()?, t.record.effort.clone())));
    let (model, effort) = ran.map_or((None, None), |(m, e)| (Some(m), e));
    Facts {
        id: r.meta.id.clone(),
        cwd: r.meta.cwd.clone(),
        branch: r.meta.branch.clone(),
        title: r.doc.title.clone(),
        latest_prompt: r.doc.turns.iter().rev().filter(|t| t.kind == Kind::User).find_map(prompt_of),
        last_event_at: r.last_at.map(SystemTime::from),
        // A stopped turn hands the session back as surely as a finished one.
        awaiting_input: !r.running && r.ended.is_some(),
        open_asks: open_asks(&r.doc.turns),
        context: r.context,
        model,
        effort,
        forked_from: r.meta.forked_from.clone(),
        history_base: r.meta.history_base.clone(),
        tools,
        warning: None,
    }
}

/// The questions asked without waiting since the last prompt, which would have answered them; one that says nothing
/// opens no card to answer or close.
fn open_asks(turns: &[Turn]) -> Vec<String> {
    let since = turns.iter().rev().take_while(|t| t.kind != Kind::User);
    since.flat_map(|t| t.calls()).filter(|c| c.name == super::ASK_ASYNC && says_something(&c.input)).map(|c| c.id.clone()).collect()
}

fn says_something(ask: &serde_json::Value) -> bool {
    let questions = ask.get("questions").and_then(|q| q.as_array());
    questions.into_iter().flatten().any(|q| !question_text(q).trim().is_empty())
}

/// A prompt's text, unless it has none.
fn prompt_of(t: &Turn) -> Option<String> {
    t.parts.iter().find_map(|p| match p {
        Part::Text(text) if !text.trim().is_empty() => Some(text.clone()),
        _ => None,
    })
}

/// A rollout's facts, read again only when it changed.
fn facts(path: &Path) -> Arc<Facts> {
    type Cache = HashMap<PathBuf, (Sig, Arc<Facts>)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let now = sig(path);
    let hit = cache.lock().ok().and_then(|c| c.get(path).filter(|(s, _)| *s == now).map(|(_, f)| f.clone()));
    if let Some(f) = hit {
        return f;
    }
    let loaded = Arc::new(load_facts(path));
    if let Ok(mut c) = cache.lock() {
        c.insert(path.to_path_buf(), (now, loaded.clone()));
    }
    loaded
}

/// What the fork at `path` takes from its parent (`fork_base`). The parent's lines below the fork never change, so the
/// answer is kept by that rollout and ordinal.
fn inherited(path: &Path, base: &HistoryBase) -> Option<ForkBase> {
    type Cache = HashMap<(PathBuf, u64), Option<ForkBase>>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let key = (find_rollout(&home_of(path)?, &base.thread)?, base.end_ordinal);
    if let Some(hit) = cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
        return hit;
    }
    let found = fork_base(path, base);
    if let Ok(mut c) = cache.lock() {
        c.insert(key, found.clone());
    }
    found
}

fn summary_of(rollout: &Rollout, facts: &Facts, name: Option<&String>, mtime: SystemTime) -> SessionSummary {
    let title = name.cloned().unwrap_or_else(|| facts.title.clone());
    let base = facts.history_base.as_ref().and_then(|base| inherited(&rollout.path, base)).unwrap_or_default();
    let fork_boundary = base.boundary;
    // A fork with no reply of its own yet runs on what its parent's last reply below the fork ran on.
    let ran = facts.model.clone().map(|m| (m, facts.effort.clone())).or(base.ran);
    let (model, effort) = ran.map_or((None, None), |(m, e)| (Some(m), e));
    SessionSummary {
        id: facts.id.clone(),
        file_path: rollout.path.clone(),
        project_label: facts.cwd.as_deref().map_or_else(|| "(unknown)".to_string(), paths::label_from_cwd),
        cwd: facts.cwd.clone(),
        git_branch: facts.branch.clone(),
        title: truncate_title(title.clone()),
        has_generated_title: name.is_some_and(|n| !n.trim().is_empty()),
        latest_prompt: facts.latest_prompt.clone().map(truncate_title),
        mtime,
        last_event_at: facts.last_event_at,
        awaiting_input: facts.awaiting_input,
        open_asks: facts.open_asks.clone(),
        total_tokens: facts.context,
        model,
        effort,
        forked_from: facts.forked_from.clone(),
        copied_from: None,
        copied_overlap: None,
        // A Codex turn keeps its ids in a fork: the parent's message and this file's boundary are the same turn.
        forked_from_message: fork_boundary.clone(),
        copied_from_message: None,
        fork_boundary,
        fork_label: facts.forked_from.as_ref().map(|_| truncate_title(title)),
        provider: Provider::Codex,
    }
}

pub(crate) fn discover(root: &Path) -> Result<Found> {
    let mut found = Found::default();
    let rollouts: Vec<Rollout> = index(root).sessions().cloned().collect();
    let names = titles(root);
    // A cold start reads every rollout whole, so a few at once.
    let read = par::map(&rollouts, FACT_WORKERS, |r| (sig(&r.path), facts(&r.path)));
    for (rollout, (sig, facts)) in rollouts.iter().zip(read) {
        if let Some(w) = &facts.warning {
            found.warnings.push(format!("{}: {w}", rollout.path.display()));
            continue;
        }
        for (name, n) in &facts.tools {
            *found.tools.entry(name.clone()).or_insert(0) += n;
        }
        let mtime = sig.map_or(SystemTime::UNIX_EPOCH, |(m, _)| m);
        found.sessions.push(summary_of(rollout, &facts, names.get(&rollout.id), mtime));
    }
    Ok(found)
}

/// A hash that changes when a session's rollout appears, goes or grows, or a thread is renamed.
pub(crate) fn signature(root: &Path) -> u64 {
    let rollouts: Vec<(PathBuf, Sig)> = index(root).sessions().map(|r| (r.path.clone(), sig(&r.path))).collect();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (rollouts, sig(&root.join("session_index.jsonl"))).hash(&mut h);
    h.finish()
}

/// The sessions whose rollout changed within `recent_secs`: the files cannot say whether a `codex` process still
/// holds one, so a fresh unfinished turn is what reads as running.
pub(crate) fn scan_activity(root: &Path, recent_secs: u64) -> Vec<ActivitySample> {
    let now = SystemTime::now();
    let mut out = Vec::new();
    for rollout in index(root).sessions() {
        let Some((mtime, _)) = sig(&rollout.path) else {
            continue;
        };
        if now.duration_since(mtime).map_or(0, |d| d.as_secs()) > recent_secs {
            continue;
        }
        let facts = facts(&rollout.path);
        if facts.warning.is_some() {
            continue;
        }
        out.push(ActivitySample { id: facts.id.clone(), last_event_at: facts.last_event_at, awaiting_input: facts.awaiting_input, external: None });
    }
    out
}
