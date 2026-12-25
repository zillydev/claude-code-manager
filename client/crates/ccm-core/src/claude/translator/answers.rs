//! The answers to the control requests ccm wrote, read by `request_id`.

use ccm_domain::backend::chat::{Applied, ChatEvent, HostPhase, PromptId, PromptStage, STOP_TASK};
use serde_json::Value;

use super::{Translator, run_state};
use crate::claude::{info, wire};
use crate::util::str_at;

/// A control request ccm wrote, by its `request_id`, so its answer is read by id and never by order.
pub(super) enum Own {
    Initialize,
    /// `first`: the init burst's read, whose answer releases the held prompts.
    GetSettings {
        first: bool,
    },
    /// `reread`: its answer is followed by a `get_settings` (ccm's own switch, not a recorded one).
    SetModel {
        reread: bool,
    },
    SetEffort,
    /// `apply_flag_settings` carrying `ultracode` alone.
    SetUltracode,
    SetMode(String),
    /// `stop_task`: only a refusal says anything; the task's leaving the list is its stop.
    StopTask,
    /// An interrupt with `cancel_queued`: its answer settles the taken steers whose `cancelled` waited for it.
    CancelQueued,
    /// `generate_session_title`: its answer is the title Claude wrote, or none.
    Title,
    /// An interrupt, or a subtype written around the translator: its answer changes nothing here.
    Quiet,
}

impl Translator {
    pub(super) fn control_response(&mut self, v: &Value, out: &mut Vec<ChatEvent>, replies: &mut Vec<String>) {
        let Some(response) = v.get("response") else { return };
        let Some(id) = str_at(response, "request_id") else { return };
        if self.requests.echo(id, response, out) {
            return;
        }
        // A request of nobody's (one withdrawn, an id answered twice) is dropped.
        let Some(own) = self.own.remove(id) else { return };
        let body = response.get("response").unwrap_or(&Value::Null);
        let refusal = (str_at(response, "subtype") == Some("error"))
            .then(|| str_at(response, "error").unwrap_or("Claude refused the request").to_string());
        let refused = |what: &str, reason: String| ChatEvent::Refused { what: what.to_string(), reason };
        match (own, refusal) {
            (Own::CancelQueued, refusal) => {
                // Listed as cancelled or put back: it went back on Claude's queue unread, so it never ran.
                let listed = |key: &str| body.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
                let unread: Vec<&str> =
                    if refusal.is_none() { listed("cancelled").chain(listed("put_back")).collect() } else { Vec::new() };
                self.cancel_unanswered = false;
                for uuid in std::mem::take(&mut self.deferred) {
                    let prompt = PromptId(uuid.clone());
                    if unread.contains(&uuid.as_str()) {
                        out.push(ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Steering });
                    }
                    self.steers.remove(&uuid);
                    self.taken_steers.remove(&uuid);
                    out.push(ChatEvent::Prompt { prompt, stage: PromptStage::Cancelled });
                }
            }
            (Own::Initialize, refusal) => {
                self.live = true;
                out.push(ChatEvent::Phase { phase: HostPhase::Live });
                self.release(out, replies);
                if let Some(reason) = refusal {
                    return out.push(refused("initialize", reason));
                }
                self.mode = str_at(body, "current_permission_mode").map(str::to_string);
                if let Some(info) = info::from_initialize(body) {
                    self.info = Some(info.clone());
                    out.push(ChatEvent::Info { info });
                }
                if let Some(run) = body.get("session_state").and_then(run_state) {
                    self.run = run;
                    out.push(ChatEvent::Run { run });
                }
            }
            (Own::GetSettings { first }, refusal) => {
                if first {
                    self.settings_pending = false;
                    if refusal.is_none() && info::wants_summaries(body) {
                        replies.push(wire::thinking_summaries(&self.ask(Own::Quiet)));
                    }
                    self.release(out, replies);
                }
                // While a model switch is unanswered the read may predate it; the re-read after its answer is the one shown.
                let switching = self.own.values().any(|o| matches!(o, Own::SetModel { reread: true }));
                if refusal.is_none()
                    && !switching
                    && let Some(applied) = info::applied(body)
                {
                    self.applied = applied;
                    out.push(self.settings());
                    // The init burst's read, before any switch, is what the CLI runs a session on unpicked.
                    if first && !self.model_flag {
                        self.said_default(out);
                    }
                }
            }
            // Claude names the mode it took, which need not be the one asked.
            (Own::SetMode(mode), None) => {
                self.mode = Some(str_at(body, "mode").map_or(mode, str::to_string));
                out.push(self.settings());
            }
            // Refused or not, the settings skipped while it was unanswered are read again.
            (Own::SetModel { reread }, refusal) => {
                if let Some(reason) = refusal {
                    out.push(refused("set model", reason));
                }
                if reread {
                    replies.push(wire::get_settings(&self.ask(Own::GetSettings { first: false })));
                }
            }
            (Own::SetEffort, Some(reason)) => out.push(refused("set effort", reason)),
            (Own::SetUltracode, Some(reason)) => out.push(refused("set ultracode", reason)),
            (Own::SetMode(_), Some(reason)) => out.push(refused("set mode", reason)),
            (Own::StopTask, Some(reason)) => out.push(refused(STOP_TASK, reason)),
            // A refusal is never shown: the session goes by its prompt until a later turn's ask names it.
            (Own::Title, refusal) => {
                let title = str_at(body, "title").map(str::trim).filter(|t| !t.is_empty() && refusal.is_none());
                self.title.answered(title.is_some(), refusal.is_some());
                out.extend(title.map(|name| ChatEvent::Named { name: name.to_owned() }));
            }
            _ => {}
        }
    }

    fn settings(&self) -> ChatEvent {
        ChatEvent::Settings(Applied { mode: self.mode.clone(), ..self.applied.clone() })
    }
}

impl Translator {
    /// Notes the applied model as the CLI's default in the info, reporting it when it changed.
    fn said_default(&mut self, out: &mut Vec<ChatEvent>) {
        let model = self.applied.model.clone();
        if let Some(info) = self.info.as_mut().filter(|i| model.is_some() && i.default_model != model) {
            info.default_model = model;
            out.push(ChatEvent::Info { info: info.clone() });
        }
    }
}
