//! Agy's background tasks for one host: its running command, timer and workflow steps and its live subagents
//! (`store::agy::tasks`), only those after the host's first prompt, so rows a killed CLI left `RUNNING` never show.
//! `Reconciled` reads them on the wire's tool boundaries and its disk syncs, and reports a change.

use std::path::Path;

use ccm_domain::SessionId;
use ccm_domain::backend::chat::{BackgroundTask, BackgroundTaskKind, BackgroundTaskRelation};
use claude_code_manager_core::store::agy::tasks::{LiveSubagent, TaskStep, background};
use claude_code_manager_core::store::agy::{SessionFiles, summaries};

#[derive(Default)]
pub(super) struct Inventory {
    /// The newest step before the host's first prompt; `None` until then, and nothing is read.
    after: Option<Option<i64>>,
    shown: Vec<BackgroundTask>,
}

impl Inventory {
    /// The host's first prompt goes out after step `baseline`.
    pub(super) fn begin(&mut self, baseline: Option<i64>) {
        self.after.get_or_insert(baseline);
    }

    pub(super) fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    /// The tasks `session` runs now under `root`, when they differ from the last read.
    pub(super) fn refresh(&mut self, root: &Path, session: &SessionId) -> Option<Vec<BackgroundTask>> {
        let after = self.after?;
        let id = uuid::Uuid::parse_str(session.as_str()).ok()?;
        let files = SessionFiles { root: root.to_path_buf(), id, db: super::steps::conversation_db(root, session.as_str()) };
        let read = summaries(root).and_then(|sums| background(&files, &sums, after).map_err(|e| e.to_string()));
        let (steps, subagents) = read.map_err(|err| eprintln!("ccm-core: reading agy's background tasks for {session}: {err}")).ok()?;
        let mut next: Vec<BackgroundTask> = steps.into_iter().map(step_task).chain(subagents.into_iter().map(subagent_task)).collect();
        next.sort_by_key(|t| t.started_at_ms.unwrap_or(i64::MAX));
        (next != self.shown).then(|| {
            self.shown.clone_from(&next);
            next
        })
    }
}

fn step_task(s: TaskStep) -> BackgroundTask {
    let kind = match s.tool.as_deref() {
        Some("run_command") => BackgroundTaskKind::Shell,
        Some("schedule") => BackgroundTaskKind::Timer,
        Some("run_workflow") => BackgroundTaskKind::Workflow,
        _ => BackgroundTaskKind::Other,
    };
    let first_line = s.description.lines().next().unwrap_or_default().to_owned();
    let title = s.title.clone().unwrap_or(first_line);
    BackgroundTask {
        id: s.id,
        kind,
        detail: (!s.description.is_empty() && s.description != title).then_some(s.description),
        title,
        started_at_ms: s.started.map(|t| t.timestamp_millis()),
        relation: if s.daemon { BackgroundTaskRelation::Daemon } else { BackgroundTaskRelation::Waiting },
        can_stop: false,
        tool_use_id: s.call_id,
    }
}

fn subagent_task(s: LiveSubagent) -> BackgroundTask {
    let state = if s.running { "running" } else { "finishing its own work" };
    let detail = s.type_name.as_deref().map_or_else(|| state.to_owned(), |t| format!("{t} · {state}"));
    BackgroundTask {
        id: s.id.to_string(),
        kind: BackgroundTaskKind::Subagent,
        title: s.role.or(s.type_name).unwrap_or_else(|| "Subagent".to_owned()),
        detail: Some(detail),
        started_at_ms: s.started.map(|t| t.timestamp_millis()),
        relation: BackgroundTaskRelation::Waiting,
        can_stop: false,
        tool_use_id: None,
    }
}
