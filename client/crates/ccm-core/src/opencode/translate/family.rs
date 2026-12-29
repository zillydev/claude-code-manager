//! What the session set going: its subagents, each a session of its own, and its background jobs. Whose turn started one
//! decides whose turn its result wakes, and who answers what it asks.

use std::collections::BTreeMap;

use ccm_domain::backend::chat::{BackgroundTask, BackgroundTaskKind, BackgroundTaskRelation, ChatEvent, STOP_TASK};
use serde_json::Value;

use super::calls::{For, Timer, ms};
use super::turn::Owner;
use super::{Out, Translator};
use crate::opencode::api;
use crate::timing;
use crate::util::str_at;

#[derive(Debug, Default)]
pub(super) struct Family {
    /// Each subagent's session and its parent's.
    children: BTreeMap<String, String>,
    /// What runs in the background, oldest first.
    jobs: Vec<BackgroundTask>,
    /// Whose turn started each job that an ended turn did; a subagent's job has its session's id.
    owners: BTreeMap<String, Owner>,
    /// The call that started each job, by its id in the transcript.
    calls: BTreeMap<String, String>,
    /// From when to when each command of ours that made no prompt was at work.
    pub commands: Vec<(i64, i64)>,
}

impl Family {
    pub fn has(&self, session: &str) -> bool {
        self.children.contains_key(session)
    }

    pub fn remember<'a>(&mut self, jobs: impl IntoIterator<Item = &'a str>, owner: Owner) {
        for job in jobs {
            let known = self.owners.entry(job.to_owned()).or_insert(owner);
            // A subagent told more by a later turn is that turn's too.
            *known = (*known).max(owner);
        }
    }
}

/// The job a call with `metadata` started, a command or a subagent.
pub(super) fn jobs_of(metadata: &Value) -> impl Iterator<Item = &str> {
    ["shellID", "sessionID"].into_iter().filter_map(|k| str_at(metadata, k))
}

fn task(info: &Value, call: Option<&String>) -> Option<BackgroundTask> {
    let kind = str_at(info, "kind")?;
    let text = |key: &str| str_at(info, key).map(str::to_owned);
    Some(BackgroundTask {
        id: text("id")?,
        kind: match kind {
            "shell" => BackgroundTaskKind::Shell,
            "subagent" => BackgroundTaskKind::Subagent,
            _ => BackgroundTaskKind::Other,
        },
        title: text("title").or_else(|| text("command")).unwrap_or_else(|| kind.to_owned()),
        detail: text("command").or_else(|| text("agent")),
        started_at_ms: info["time"]["started"].as_i64(),
        relation: BackgroundTaskRelation::Running,
        can_stop: true,
        tool_use_id: call.cloned(),
    })
}

impl Translator {
    /// A call named what it started; `call` is unknown where the turn is not followed.
    pub(super) fn jobs_started(&mut self, out: &mut Out, call: Option<&str>, metadata: &Value) {
        for job in jobs_of(metadata) {
            self.job_started(out, job, call);
        }
    }

    fn job_started(&mut self, out: &mut Out, job: &str, call: Option<&str>) {
        match (&mut self.turn, &self.owed) {
            (Some(turn), _) if turn.jobs.iter().any(|j| j == job) => {}
            (Some(turn), _) => turn.jobs.push(job.to_owned()),
            (None, Some(owed)) => self.family.remember([job], owed.turn.owner),
            (None, None) => {}
        }
        let Some(call) = call else { return };
        self.family.calls.insert(job.to_owned(), call.to_owned());
        if let Some(listed) = self.family.jobs.iter_mut().find(|t| t.id == job && t.tool_use_id.as_deref() != Some(call)) {
            listed.tool_use_id = Some(call.to_owned());
            self.tell_jobs(out);
        }
    }

    /// `session.created`, of any session.
    pub(super) fn session_created(&mut self, event: &Value) {
        let data = &event["data"];
        if let (Some(child), Some(parent)) = (str_at(data, "sessionID"), str_at(data, "parentID"))
            && (parent == self.session || self.family.has(parent))
        {
            self.child(child, parent, event["created"].as_i64().unwrap_or(0));
        }
    }

    /// `child` works for `parent` since `at`. A command of ours may have started it, with no turn and no call to say so; a
    /// call of somebody else's turn still says so of its own.
    fn child(&mut self, child: &str, parent: &str, at: i64) {
        let new = self.family.children.insert(child.to_owned(), parent.to_owned()).is_none();
        if new && parent == self.session && !self.family.calls.contains_key(child) && self.ran_command(at) {
            self.family.remember([child], Owner::Ours);
        }
    }

    /// Whose turn started `job`: nobody's we know of is somebody else's.
    pub(super) fn job_owner(&self, job: &str) -> Owner {
        let running = self.turn.as_ref().filter(|t| t.jobs.iter().any(|j| j == job)).map(|t| t.owner);
        if let Some(owner) = running.max(self.family.owners.get(job).copied()) {
            return owner;
        }
        // Started by a subagent, whose own starter answers for it.
        self.family.children.get(job).filter(|parent| self.family.has(parent)).map_or(Owner::Shared, |parent| self.job_owner(parent))
    }

    /// Whose the turn is that `session` works for.
    pub(super) fn session_owner(&self, session: &str) -> Owner {
        if session == self.session { self.turn.as_ref().map_or(Owner::Shared, |t| t.owner) } else { self.job_owner(session) }
    }

    pub(super) fn tell_jobs(&mut self, out: &mut Out) {
        self.calls.unset(Timer::Woken);
        out.events.push(ChatEvent::BackgroundTasks { tasks: self.family.jobs.clone() });
    }

    /// Tells that a job ended, if that still waited for the turn it was to wake.
    pub(super) fn tell_ended_jobs(&mut self, out: &mut Out) {
        if self.calls.unset(Timer::Woken) {
            self.tell_jobs(out);
        }
    }

    /// `experimental.job.updated`. Every ordinary command says that it ended, so only one that runs is news.
    pub(super) fn job_updated(&mut self, out: &mut Out, info: &Value, now: i64) {
        let session = str_at(info, "sessionID").unwrap_or_default();
        if session != self.session && !self.family.has(session) {
            return;
        }
        let Some(task) = str_at(info, "id").and_then(|id| task(info, self.family.calls.get(id))) else { return };
        let before = self.family.jobs.clone();
        let at = self.family.jobs.iter().position(|t| t.id == task.id);
        let status = str_at(info, "status").unwrap_or_default();
        // The model hears of a result in a turn of its own, which begins at once: in between the chat is not done. A command
        // that ccm stopped wakes none.
        let stopped = status == "cancelled" && task.kind == BackgroundTaskKind::Shell;
        let wakes = at.is_some() && self.turn.is_none() && status != "running" && !stopped;
        match (status == "running", at) {
            (true, Some(at)) => self.family.jobs[at] = task,
            (true, None) => self.family.jobs.push(task),
            (false, Some(at)) => drop(self.family.jobs.remove(at)),
            (false, None) => {}
        }
        self.note_child(info);
        if wakes {
            self.calls.set(Timer::Woken, now + ms(timing::OPENCODE_LOOK));
        } else if self.family.jobs != before {
            self.tell_jobs(out);
        }
    }

    fn note_child(&mut self, info: &Value) {
        if let (Some(child), Some(parent)) = (str_at(info, "childSessionID"), str_at(info, "sessionID")) {
            self.child(child, parent, info["time"]["started"].as_i64().unwrap_or(0));
        }
    }

    /// The jobs that run are exactly what a read lists.
    pub(super) fn jobs_are(&mut self, out: &mut Out, jobs: &[Value]) {
        let running: Vec<&Value> = jobs.iter().filter(|j| str_at(j, "status") == Some("running")).collect();
        running.iter().for_each(|info| self.note_child(info));
        let call = |info: &Value| str_at(info, "id").and_then(|id| self.family.calls.get(id));
        let listed: Vec<BackgroundTask> = running.iter().filter_map(|info| task(info, call(info))).collect();
        if self.family.jobs != listed {
            self.family.jobs = listed;
            self.tell_jobs(out);
        }
    }

    /// An event of a subagent's own: only what it asked for is drawn here.
    pub(super) fn child_event(&mut self, out: &mut Out, session: &str, kind: &str, data: &Value) {
        if !self.family.has(session) {
            return;
        }
        match kind {
            "tool.success" | "tool.failed" => {
                let (message, call) = (str_at(data, "assistantMessageID"), str_at(data, "id"));
                self.close_call_cards(out, message.unwrap_or_default(), call.unwrap_or_default());
            }
            "execution.succeeded" | "execution.failed" | "execution.interrupted" | "deleted" => self.close_session_cards(out, session),
            _ => {}
        }
    }

    pub(super) fn stop_task(&mut self, out: &mut Out, task: &str) {
        self.cancel_job(out, task, true);
    }

    fn cancel_job(&mut self, out: &mut Out, id: &str, asked: bool) {
        let shell = self.family.jobs.iter().any(|t| t.id == id && t.kind == BackgroundTaskKind::Shell);
        self.call(out, api::cancel_job(id, shell), For::CancelJob { asked });
    }

    pub(super) fn job_cancel_answered(&mut self, out: &mut Out, refused: bool, body: &Value) {
        if refused {
            let reason = str_at(body, "message").unwrap_or("OpenCode could not stop it").to_owned();
            out.events.push(ChatEvent::Refused { what: STOP_TASK.into(), reason });
        }
    }

    fn our_jobs(&self) -> Vec<String> {
        self.family.jobs.iter().map(|t| t.id.clone()).filter(|id| self.job_owner(id) == Owner::Ours).collect()
    }

    /// Closing: takes back or ends all that is ours, and nothing else. A turn that starts meanwhile is ended as soon as
    /// it proves ours.
    pub(super) fn leave(&mut self, out: &mut Out) {
        self.take_unsent();
        self.take_back(out);
        self.leave_turn(out);
        for job in self.our_jobs() {
            self.cancel_job(out, &job, false);
        }
        self.keep_rules(out);
    }

    /// Whether nothing of ours is left. Whose a turn is that took nothing yet is not known, so it is waited for.
    pub(super) fn left(&self) -> bool {
        self.conn == super::Conn::Up
            && self.calls.all_answered()
            && self.ours.is_empty()
            && self.owed.is_none()
            && self.turn.as_ref().is_none_or(|t| t.owner == Owner::Shared)
            && self.our_jobs().is_empty()
    }
}
