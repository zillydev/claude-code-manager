//! A logical turn spans the prompt RPCs separated by a recoverable 404. Only the user prompts belong to the host's queue.

use std::path::Path;
use std::sync::{Arc, Weak, mpsc};

use ccm_domain::backend::chat::{Activity, ChatEvent, PromptId, PromptStage, RunState, TurnFailure};

use super::{Shared, steps};
use crate::driver::{ChatDriver, DriverInput, Placement};
use crate::util::thread;

#[derive(Default)]
pub(super) struct Retry {
    pub(super) wire: Option<Weak<dyn ChatDriver>>,
    attempt: usize,
    // A Stop can reach an idle wire while its reply is still waiting for reconciliation.
    halted: bool,
    pending: Option<Pending>,
    // The wire ends each RPC with prompt completions, Idle and an empty activity, even when the logical turn continues.
    skip_tail: bool,
    held: Vec<PromptId>,
    auto: Option<PromptId>,
}

struct Pending {
    id: PromptId,
    wake: mpsc::Sender<()>,
    stopped: bool,
    failure: TurnFailure,
}

fn transient(status: Option<u16>, message: &str) -> bool {
    if status != Some(404) {
        return false;
    }
    let message = message.to_ascii_lowercase();
    message.contains("not_found") || message.contains("requested entity was not found")
}

impl Retry {
    pub(super) fn schedule(&mut self, failure: &TurnFailure, db: &Path, shared: &Arc<Shared>, out: &mut Vec<ChatEvent>) -> bool {
        let Some(&delay) = shared.delays.get(self.attempt) else { return false };
        if self.halted || self.wire.is_none() || !transient(failure.status, &failure.message) || !steps::answered(db).unwrap_or(false) {
            return false;
        }
        let now = (shared.clock)();
        let id = PromptId(uuid::Uuid::new_v4().to_string());
        let (wake, wait) = mpsc::channel();
        let owner = Arc::downgrade(shared);
        let next = id.clone();
        let timer = thread("ccm-agy-retry", move || {
            if wait.recv_timeout(delay) != Err(mpsc::RecvTimeoutError::Disconnected)
                && let Some(owner) = owner.upgrade()
            {
                owner.send(|state| state.retry.fire(next));
            }
        });
        if let Err(err) = timer {
            eprintln!("ccm-core: starting agy's retry timer: {err}");
            return false;
        }
        self.pending = Some(Pending { id, wake, stopped: false, failure: failure.clone() });
        self.attempt += 1;
        self.skip_tail = true;
        self.held.clone_from(&failure.prompts);
        let activity = Activity {
            label: Some("retrying".into()),
            since_ms: Some(now),
            retry: Some((self.attempt as u32, shared.delays.len() as u32)),
            retry_cause: Some("server".into()),
            retry_at_ms: Some(now.saturating_add(delay.as_millis() as i64)),
            ..Activity::default()
        };
        out.push(ChatEvent::Activity { activity });
        true
    }

    fn fire(&mut self, id: PromptId) -> Vec<ChatEvent> {
        // Check ownership again under the input lock: a prompt or close can win even after the timeout elapsed.
        let Some(pending) = self.pending.take_if(|p| p.id == id) else { return Vec::new() };
        if !pending.stopped {
            let input = DriverInput::Prompt { prompt: id.clone(), text: "continue".into(), images: Vec::new(), place: Placement::Turn };
            if let Some(wire) = self.wire.as_ref().and_then(Weak::upgrade)
                && wire.input(input).is_ok()
            {
                // The translator queues Started, Running and requesting together on the warm wire.
                self.auto = Some(id);
                return Vec::new();
            }
        }
        self.end_wait((!pending.stopped).then_some(pending.failure))
    }

    pub(super) fn cancelled(&mut self, prompt: &PromptId) -> Option<Vec<ChatEvent>> {
        if self.attempt == 0 || self.auto.as_ref() != Some(prompt) {
            return None;
        }
        // A continuation held behind a config change has no prompt RPC to report the stop.
        Some(self.end_wait(None))
    }

    fn end_wait(&mut self, failure: Option<TurnFailure>) -> Vec<ChatEvent> {
        self.auto = None;
        let interrupted = failure.is_none();
        let mut out = Vec::new();
        if let Some(failure) = failure {
            out.push(ChatEvent::Failure { failure });
        }
        out.push(ChatEvent::TurnEnded { ok: interrupted, interrupted, local: false, text: None });
        self.finish(&mut out);
        out.push(ChatEvent::Run { run: RunState::Idle });
        out.push(ChatEvent::Activity { activity: Activity::default() });
        out
    }

    pub(super) fn interrupt(&mut self) -> bool {
        let Some(pending) = &mut self.pending else {
            self.halted = true;
            return false;
        };
        // Only the timer may call the sink here: the caller holds the hosts' lock.
        pending.stopped = true;
        pending.wake.send(()).ok();
        true
    }

    pub(super) fn cancel(&mut self) {
        self.pending = None;
        self.halted = false;
    }

    pub(super) fn close(&mut self) -> Option<TurnFailure> {
        self.wire = None;
        self.pending.take().map(|pending| pending.failure)
    }

    pub(super) fn started(&mut self, prompt: &PromptId, out: &mut Vec<ChatEvent>) {
        if self.auto.as_ref() != Some(prompt) {
            self.finish(out);
            self.auto = None;
        }
        self.skip_tail = false;
    }

    pub(super) fn finish(&mut self, out: &mut Vec<ChatEvent>) {
        self.attempt = 0;
        out.extend(self.held.drain(..).map(|prompt| ChatEvent::Prompt { prompt, stage: PromptStage::Completed }));
    }

    pub(super) fn user_prompts(&self, prompts: &mut Vec<PromptId>) {
        if let Some(auto) = &self.auto
            && prompts.first() == Some(auto)
        {
            prompts.splice(..1, self.held.iter().cloned());
        }
    }

    pub(super) fn hidden(&mut self, event: &mut ChatEvent) -> bool {
        match event {
            ChatEvent::Run { run: RunState::Idle } | ChatEvent::Prompt { stage: PromptStage::Completed, .. } if self.skip_tail => true,
            ChatEvent::Activity { activity } if self.skip_tail && activity.label.is_none() => {
                self.skip_tail = false;
                true
            }
            ChatEvent::Activity { .. } if self.pending.is_some() => true,
            ChatEvent::Prompt { prompt, .. } | ChatEvent::PromptSettled { prompt, .. } => self.auto.as_ref() == Some(prompt),
            ChatEvent::StreamStart { prompts, .. } => {
                self.user_prompts(prompts);
                false
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_explicit_404_with_the_missing_entity_message_is_transient() {
        for message in ["not_Found", "Requested ENTITY was not found.", "API error: NOT_FOUND (code 404)"] {
            assert!(transient(Some(404), message));
            assert!(!transient(None, message));
            assert!(!transient(Some(500), message));
        }
        assert!(!transient(Some(404), "Unknown endpoint"));
    }

    #[test]
    fn a_late_started_event_cannot_undo_stop_before_the_next_user_input() {
        let mut retry = Retry::default();
        assert!(!retry.interrupt());
        retry.started(&PromptId("user".into()), &mut Vec::new());
        assert!(retry.halted);
        retry.cancel();
        assert!(!retry.halted);
    }

    #[test]
    fn cancelling_a_held_continuation_stops_the_logical_turn_once() {
        let user = PromptId("user".into());
        let auto = PromptId("continue".into());
        let mut retry = Retry { attempt: 1, auto: Some(auto.clone()), held: vec![user.clone()], ..Retry::default() };
        assert!(!retry.interrupt());
        assert_eq!(retry.cancelled(&user), None);
        assert_eq!(
            retry.cancelled(&auto),
            Some(vec![
                ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text: None },
                ChatEvent::Prompt { prompt: user, stage: PromptStage::Completed },
                ChatEvent::Run { run: RunState::Idle },
                ChatEvent::Activity { activity: Activity::default() },
            ])
        );
        assert_eq!(retry.cancelled(&auto), None);
        assert_eq!(retry.attempt, 0);
    }

    fn waiting(id: PromptId) -> (Retry, mpsc::Receiver<()>) {
        let (wake, wait) = mpsc::channel();
        let failure = serde_json::from_value(serde_json::json!({"kind":"invalid_request", "message":"NOT_FOUND", "prompts":[]}))
            .unwrap_or_else(|e| panic!("{e}"));
        let pending = Pending { id, wake, stopped: false, failure };
        (Retry { pending: Some(pending), ..Retry::default() }, wait)
    }

    #[test]
    fn an_unsent_continuation_reports_the_failure_before_ending_the_turn() {
        let id = PromptId("continue".into());
        let (mut retry, _) = waiting(id.clone());
        let events = retry.fire(id);
        assert!(matches!(
            events.as_slice(),
            [ChatEvent::Failure { failure }, ChatEvent::TurnEnded { ok: false, interrupted: false, .. }, ..] if failure.message == "NOT_FOUND"
        ));
    }

    #[test]
    fn a_timeout_that_lost_to_user_input_cannot_consume_the_next_timer() {
        let id = PromptId("next".into());
        let (mut retry, wait) = waiting(id.clone());
        assert!(retry.fire(PromptId("stale".into())).is_empty());
        assert!(retry.interrupt());
        assert_eq!(wait.try_recv(), Ok(()));
        assert!(matches!(retry.fire(id.clone()).first(), Some(ChatEvent::TurnEnded { interrupted: true, .. })));
        assert!(retry.fire(id).is_empty());
    }
}
