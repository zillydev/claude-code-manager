//! Discovery: every provider's sessions as `SessionRow`s, and the activity probe the status poller folds.

use std::time::{SystemTime, UNIX_EPOCH};

use ccm_domain::{LineageRefs, Provider, SessionId, SessionRow, SessionState};
use claude_code_manager_core::session::summary::SessionSummary;
use claude_code_manager_core::store::paths::Roots;
use claude_code_manager_core::store::{self, DiscoverCache, External};

/// What one discovery found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Discovered {
    /// Most recently changed first.
    pub rows: Vec<SessionRow>,
    /// A file or root that could not be read while the rest could.
    pub warnings: Vec<String>,
    /// Every tool called across the sessions, most used first, for global find's `tool:` suggestions.
    pub tools: Vec<(String, usize)>,
}

/// A session the activity probe found worth a look: recently touched, open in an outside `agy`, or in an OpenCode turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    pub session: SessionId,
    /// The newest conversation turn, epoch milliseconds.
    pub last_event_ms: Option<i64>,
    pub awaiting_input: bool,
    /// What an outside process holding the session is doing; `None` where the files cannot say (`store::ActivitySample`).
    pub external: Option<External>,
}

pub(super) fn discover(roots: &Roots, cache: &DiscoverCache) -> Result<Discovered, String> {
    let found = store::discover(roots, cache).map_err(|e| format!("{e:#}"))?;
    let mut warnings = found.warnings;
    let mut rows = Vec::with_capacity(found.sessions.len());
    for summary in &found.sessions {
        match row(summary) {
            Ok(r) => rows.push(r),
            Err(e) => warnings.push(format!("{}: {e}", summary.file_path.display())),
        }
    }
    let tools = found.tool_counts.into_iter().map(|t| (t.name, t.count)).collect();
    Ok(Discovered { rows, warnings, tools })
}

pub(super) fn activity(roots: &Roots, recent_secs: u64) -> Vec<Activity> {
    store::scan_activity(roots, recent_secs)
        .into_iter()
        .filter_map(|s| {
            let session = SessionId::new(s.id).ok()?;
            Some(Activity { session, last_event_ms: s.last_event_at.map(epoch_ms), awaiting_input: s.awaiting_input, external: s.external })
        })
        .collect()
}

/// A summary as a list row, idle until the backend lays what the session is doing over it.
fn row(s: &SessionSummary) -> Result<SessionRow, String> {
    let id = SessionId::new(s.id.as_str()).map_err(|e| e.to_string())?;
    Ok(SessionRow {
        id,
        machine: Default::default(),
        title: s.title.clone(),
        has_generated_title: s.has_generated_title,
        project: s.project_label.clone(),
        state: SessionState::Idle,
        provider: provider(s.provider),
        cwd: s.cwd.clone(),
        git_branch: s.git_branch.clone(),
        file_path: s.file_path.display().to_string(),
        mtime_ms: epoch_ms(s.mtime),
        last_event_ms: s.last_event_at.map(epoch_ms),
        latest_prompt: s.latest_prompt.clone(),
        awaiting_input: s.awaiting_input,
        open_asks: s.open_asks.clone(),
        total_tokens: s.total_tokens,
        model: s.model.clone(),
        effort: s.effort.clone(),
        spawned_by: None,
        automation: None,
        lineage: LineageRefs {
            forked_from: s.forked_from.as_deref().and_then(|p| SessionId::new(p).ok()),
            forked_from_message: s.forked_from_message.clone(),
            copied_from: s.copied_from.as_deref().and_then(|p| SessionId::new(p).ok()),
            copied_from_message: s.copied_from_message.clone(),
            copied_overlap: s.copied_overlap.map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
            fork_boundary: s.fork_boundary.clone(),
            fork_label: s.fork_label.clone(),
        },
    })
}

/// The client's name for a provider of the shared store.
pub fn provider(p: store::Provider) -> Provider {
    match p {
        store::Provider::Claude => Provider::Claude,
        store::Provider::Agy => Provider::Agy,
        store::Provider::Codex => Provider::Codex,
        store::Provider::OpenCode => Provider::OpenCode,
    }
}

/// Epoch milliseconds; a time before 1970 counts back from it.
pub(super) fn epoch_ms(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_millis()).unwrap_or(i64::MAX),
    }
}
