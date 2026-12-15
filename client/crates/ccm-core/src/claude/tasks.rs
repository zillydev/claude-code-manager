//! Claude's background tasks: `background_tasks_changed` says which run (an `ambient` one is Claude's own), and
//! `task_started` (joined by `tool_use_id` to the `Bash` or `Agent` call that began it) and `task_progress` say what
//! each is. A slow foreground Bash also says `task_started` (`is_backgrounded: false`) but is never listed.

use std::collections::{HashMap, HashSet};

use ccm_domain::backend::chat::{BackgroundTask, BackgroundTaskKind, BackgroundTaskRelation};
use serde_json::Value;

use crate::util::str_at;

/// What a tool call that may start a task asked for.
#[derive(Clone, Debug, Default)]
struct Call {
    command: Option<String>,
    subagent: Option<String>,
    description: Option<String>,
}

/// What Claude said of one task outside the list.
#[derive(Clone, Debug, Default)]
struct Known {
    tool_use_id: Option<String>,
    description: Option<String>,
    subagent: Option<String>,
    progress: Option<String>,
}

/// One entry of the latest `background_tasks_changed`.
#[derive(Clone, Debug)]
struct Listed {
    id: String,
    task_type: String,
    description: Option<String>,
    subagent: Option<String>,
    start_ms: Option<i64>,
}

#[derive(Default)]
pub(super) struct Tasks {
    /// `Bash` and `Agent` calls by `tool_use` id, kept while a task may name them.
    calls: HashMap<String, Call>,
    known: HashMap<String, Known>,
    listed: Vec<Listed>,
    /// When each listed task was first heard of, for a list entry with no `start_time`.
    seen: HashMap<String, i64>,
    shown: Vec<BackgroundTask>,
}

impl Tasks {
    /// An `assistant` line, the main thread's or a subagent's: the calls a task may name later.
    pub(super) fn assistant(&mut self, v: &Value) {
        let blocks = v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten();
        for block in blocks.filter(|b| str_at(b, "type") == Some("tool_use")) {
            let (Some(id), Some(input)) = (str_at(block, "id"), block.get("input")) else { continue };
            let text = |key| str_at(input, key).map(str::to_owned);
            let call = match str_at(block, "name") {
                Some("Bash") => Call { command: text("command"), ..Call::default() },
                Some("Agent" | "Task") => Call { subagent: text("subagent_type"), description: text("description"), ..Call::default() },
                _ => continue,
            };
            self.calls.insert(id.to_owned(), call);
        }
    }

    /// A task `system` line; the whole list when what it shows changed.
    pub(super) fn system(&mut self, v: &Value, subtype: &str, now_ms: i64) -> Option<Vec<BackgroundTask>> {
        match subtype {
            "background_tasks_changed" => {
                let entries = v.get("tasks").and_then(Value::as_array).into_iter().flatten();
                let now: Vec<Listed> =
                    entries.filter(|t| t.get("ambient").and_then(Value::as_bool) != Some(true)).filter_map(listed).collect();
                let before = std::mem::replace(&mut self.listed, now);
                for l in &self.listed {
                    self.seen.entry(l.id.clone()).or_insert(now_ms);
                }
                // A task that left the list ended: its call and what was said of it go with it.
                let gone: Vec<String> = before.into_iter().map(|b| b.id).filter(|id| !self.listed.iter().any(|l| l.id == *id)).collect();
                gone.iter().for_each(|id| self.forget(id));
            }
            "task_started" => {
                let id = str_at(v, "task_id")?;
                if v.get("is_backgrounded").and_then(Value::as_bool) != Some(false) {
                    self.seen.entry(id.to_owned()).or_insert(now_ms);
                }
                let known = self.known.entry(id.to_owned()).or_default();
                known.tool_use_id = str_at(v, "tool_use_id").map(str::to_owned);
                known.description = str_at(v, "description").map(str::to_owned);
                known.subagent = str_at(v, "subagent_type").map(str::to_owned);
            }
            "task_progress" => {
                let id = str_at(v, "task_id")?;
                let progress = ["summary", "description", "last_tool_name"].into_iter().find_map(|k| str_at(v, k)).map(str::to_owned);
                self.known.entry(id.to_owned()).or_default().progress = progress;
            }
            _ => return None,
        }
        let next: Vec<BackgroundTask> = self.listed.iter().map(|l| self.task(l)).collect();
        (next != self.shown).then(|| {
            self.shown.clone_from(&next);
            next
        })
    }

    /// A model turn ended: a foreground task (never backgrounded, so never seen) is over, and a call no task names
    /// was a foreground one.
    pub(super) fn turn_ended(&mut self) {
        let over: Vec<String> = self.known.keys().filter(|id| !self.seen.contains_key(*id)).cloned().collect();
        over.iter().for_each(|id| self.forget(id));
        let named: HashSet<&String> = self.known.values().filter_map(|k| k.tool_use_id.as_ref()).collect();
        self.calls.retain(|id, _| named.contains(id));
    }

    fn forget(&mut self, id: &str) {
        self.seen.remove(id);
        if let Some(t) = self.known.remove(id).and_then(|k| k.tool_use_id) {
            self.calls.remove(&t);
        }
    }

    fn task(&self, l: &Listed) -> BackgroundTask {
        let known = self.known.get(&l.id);
        let tool_use_id = known.and_then(|k| k.tool_use_id.clone());
        let call = tool_use_id.as_ref().and_then(|t| self.calls.get(t));
        let kind = kind(&l.task_type);
        let description = l.description.clone().or_else(|| known.and_then(|k| k.description.clone()));
        let description = description.or_else(|| call.and_then(|c| c.description.clone()));
        let detail = match kind {
            BackgroundTaskKind::Shell => call.and_then(|c| c.command.clone()),
            _ => {
                let subagent = l.subagent.clone().or_else(|| known.and_then(|k| k.subagent.clone()));
                let subagent = subagent.or_else(|| call.and_then(|c| c.subagent.clone()));
                let progress = known.and_then(|k| k.progress.clone()).filter(|p| Some(p) != description.as_ref());
                let parts: Vec<String> = subagent.into_iter().chain(progress).collect();
                (!parts.is_empty()).then(|| parts.join(" · "))
            }
        };
        let title = description.or_else(|| detail.clone()).unwrap_or_else(|| untitled(kind).to_owned());
        BackgroundTask {
            id: l.id.clone(),
            kind,
            title,
            detail,
            started_at_ms: l.start_ms.or_else(|| self.seen.get(&l.id).copied()),
            relation: BackgroundTaskRelation::Running,
            can_stop: true,
            tool_use_id,
        }
    }
}

fn listed(t: &Value) -> Option<Listed> {
    Some(Listed {
        id: str_at(t, "task_id")?.to_owned(),
        task_type: str_at(t, "task_type").unwrap_or_default().to_owned(),
        description: str_at(t, "description").filter(|d| !d.trim().is_empty()).map(str::to_owned),
        subagent: str_at(t, "subagent_type").map(str::to_owned),
        start_ms: t.get("start_time").and_then(Value::as_i64),
    })
}

fn kind(task_type: &str) -> BackgroundTaskKind {
    match task_type {
        "local_bash" => BackgroundTaskKind::Shell,
        "local_agent" | "remote_agent" => BackgroundTaskKind::Subagent,
        "local_workflow" => BackgroundTaskKind::Workflow,
        _ => BackgroundTaskKind::Other,
    }
}

fn untitled(kind: BackgroundTaskKind) -> &'static str {
    match kind {
        BackgroundTaskKind::Shell => "Background command",
        BackgroundTaskKind::Subagent => "Subagent",
        BackgroundTaskKind::Workflow => "Workflow",
        BackgroundTaskKind::Timer => "Timer",
        BackgroundTaskKind::Other => "Background task",
    }
}
