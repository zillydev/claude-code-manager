//! Agy's background tasks for one host: its running command, timer and workflow steps and its live subagents
//! (`store::agy::tasks`), only those after the host's first prompt, so rows a killed CLI left `RUNNING` never show.
//! `Reconciled` reads them on the wire's tool boundaries and its disk syncs, and reports a change.

use std::path::Path;

use ccm_domain::SessionId;
use ccm_domain::backend::chat::{Activity, BackgroundTask, BackgroundTaskKind, BackgroundTaskRelation, ChatEvent, PromptStage};
use ccm_domain::machines::queue::WAITING_TASKS;
use claude_code_manager_core::store::agy::tasks::{LiveSubagent, TaskStep, background};
use claude_code_manager_core::store::agy::{SessionFiles, summaries};

#[derive(Default)]
pub(super) struct Inventory {
    /// The newest step before the host's first prompt; `None` until then, and nothing is read.
    after: Option<Option<i64>>,
    shown: Vec<BackgroundTask>,
    /// The parent summary can change between wire events, with the same tasks still listed.
    waiting: bool,
    gap: Option<Activity>,
    fresh: bool,
}

impl Inventory {
    /// The host's first prompt goes out after step `baseline`.
    pub(super) fn begin(&mut self, baseline: Option<i64>) {
        self.after.get_or_insert(baseline);
    }

    pub(super) fn prompt_started(&mut self) {
        self.gap = None;
        self.fresh = true;
    }

    pub(super) fn rpc_ended(&mut self) {
        self.gap = None;
        self.fresh = false;
    }

    pub(super) fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    // Only a gap between model calls can be a wait. A new prompt or stream outranks a lagging SQLite row.
    pub(super) fn wire(&mut self, event: &mut ChatEvent) -> Option<ChatEvent> {
        match event {
            ChatEvent::Activity { activity } => {
                // The opening request starts the first model call, even if SQLite still reports a wait.
                if std::mem::take(&mut self.fresh) {
                    return None;
                }
                self.gap = (activity.label.as_deref() == Some("requesting")).then(|| activity.clone());
                if self.gap.is_some() && self.waiting {
                    activity.label = Some(WAITING_TASKS.into());
                }
            }
            ChatEvent::Prompt { stage: PromptStage::Steering, .. } => {
                return self.gap.take().filter(|_| self.waiting).map(|activity| ChatEvent::Activity { activity });
            }
            ChatEvent::TurnEnded { .. } => self.rpc_ended(),
            _ => {}
        }
        None
    }

    pub(super) fn refresh(&mut self, root: &Path, session: &SessionId) -> Vec<ChatEvent> {
        let Some((next, waiting)) = self.read(root, session) else { return Vec::new() };
        let mut events = Vec::new();
        if next != self.shown {
            self.shown.clone_from(&next);
            events.push(ChatEvent::BackgroundTasks { tasks: next });
        }
        if self.waiting != waiting {
            self.waiting = waiting;
            if let Some(mut activity) = self.gap.clone() {
                if waiting {
                    activity.label = Some(WAITING_TASKS.into());
                }
                events.push(ChatEvent::Activity { activity });
            }
        }
        events
    }

    fn read(&self, root: &Path, session: &SessionId) -> Option<(Vec<BackgroundTask>, bool)> {
        let after = self.after?;
        let id = uuid::Uuid::parse_str(session.as_str()).ok()?;
        let files = SessionFiles { root: root.to_path_buf(), id, db: super::steps::conversation_db(root, session.as_str()) };
        let read = summaries(root).and_then(|sums| {
            let waiting = sums.rows.get(&id).is_some_and(|r| r.waiting);
            background(&files, &sums, after).map(|tasks| (tasks, waiting)).map_err(|e| e.to_string())
        });
        let ((steps, subagents), waiting) =
            read.map_err(|err| eprintln!("ccm-core: reading agy's background tasks for {session}: {err}")).ok()?;
        let mut next: Vec<BackgroundTask> = steps.into_iter().map(step_task).chain(subagents.into_iter().map(subagent_task)).collect();
        next.sort_by_key(|t| t.started_at_ms.unwrap_or(i64::MAX));
        let waiting = waiting && next.iter().any(|t| t.relation == BackgroundTaskRelation::Waiting);
        Some((next, waiting))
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
