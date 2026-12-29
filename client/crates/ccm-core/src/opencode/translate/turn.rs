//! The turn: one `execution.started … succeeded|failed|interrupted` of the service, whoever's prompts it holds, how it
//! is stopped and how it ends.

use std::collections::BTreeMap;

use ccm_domain::backend::chat::{ChatEvent, PromptId, PromptStage, RunState, TurnFailure};
use serde_json::Value;

use super::calls::For;
use super::prompts::stage;
use super::{Conn, Out, Stamp, Translator};
use crate::opencode::api;
use crate::util::str_at;

/// Whose a turn is, by the prompts it was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Owner {
    /// Nothing was delivered yet, which a turn's start does not wait for.
    Unknown,
    Ours,
    /// Another client has a prompt in it, for good.
    Shared,
}

#[derive(Clone, Debug)]
pub(super) struct Turn {
    pub began: Stamp,
    pub owner: Owner,
    /// Our prompts it took, oldest first.
    pub prompts: Vec<Taken>,
    /// Every message it was given: a row may be read before its delivery is heard.
    pub messages: Vec<String>,
    /// The background jobs started in it.
    pub jobs: Vec<String>,
    /// Its last text.
    pub answer: Option<String>,
    /// The compactions of ours that failed, which the turn's own end does not say, by their messages.
    pub failed: BTreeMap<String, Value>,
    pub tokens: u64,
    /// Interrupted because the chat closes.
    pub left: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Taken {
    pub prompt: PromptId,
    pub message: String,
    pub text: String,
}

impl Turn {
    pub fn has(&self, message: &str) -> bool {
        self.messages.iter().any(|m| m == message)
    }
}

/// A Stop that has not settled: something it reached may still run.
#[derive(Debug, Default)]
pub(super) struct Stop {
    /// An interrupt went out since, and was not lost.
    pub sent: bool,
    /// The turn it was meant for is open.
    pub met: bool,
    /// That turn's end was told; only prompts are left to say what became of them.
    pub told: bool,
    /// Prompts it let go of, oldest first, the last `unsent` of which the service never had.
    pub cancelled: Vec<PromptId>,
    pub unsent: usize,
}

/// The service will resume a turn the host saw stopped.
#[derive(Debug)]
pub(super) struct Owed {
    pub turn: Turn,
    /// When the interrupt that is still unanswered, or was answered well, went out.
    pub sent_ms: Option<i64>,
    /// The service said that it goes on.
    resumed: bool,
    /// An interrupt that went out when the service had to have resumed it found nothing to stop.
    missed: bool,
}

impl Owed {
    pub fn new(turn: Turn) -> Owed {
        Owed { turn, sent_ms: None, resumed: false, missed: false }
    }

    /// Nobody resumed it, so there is nothing left to stop.
    pub fn is_void(&self) -> bool {
        self.missed && !self.resumed
    }
}

pub(super) enum Outcome {
    Succeeded,
    /// With the service's `{type, message, status?, retryAfterMs?}`.
    Failed(Value),
    Interrupted,
}

impl Outcome {
    pub fn of_row(row: &Value) -> Outcome {
        match str_at(row, "outcome") {
            Some("failed") => Outcome::Failed(row["error"].clone()),
            Some("interrupted") => Outcome::Interrupted,
            _ => Outcome::Succeeded,
        }
    }
}

impl Translator {
    pub(super) fn begin(&mut self, out: &mut Out, began: Stamp, now: i64) {
        self.turn = Some(Turn {
            began,
            owner: Owner::Unknown,
            prompts: Vec::new(),
            messages: Vec::new(),
            jobs: Vec::new(),
            answer: None,
            failed: BTreeMap::new(),
            tokens: 0,
            left: false,
        });
        self.stream.reset();
        if let Some(stop) = &mut self.stop {
            // The interrupt that went out may have come too early for this one.
            stop.sent = false;
        }
        out.events.push(ChatEvent::Run { run: RunState::Running });
        self.activity(out, Some("requesting"), now);
        self.tell_ended_jobs(out);
        self.show_folder_forms(out);
    }

    /// `execution.started`: a turn began, or the service resumed the open one after a restart.
    pub(super) fn started(&mut self, out: &mut Out, stamp: Stamp, now: i64) {
        match &mut self.turn {
            None if self.owed.is_some() => {
                if let Some(owed) = &mut self.owed {
                    owed.resumed = true;
                }
                self.interrupt_owed(out, now);
            }
            None => self.begin(out, stamp, now),
            // The start of a turn that a read told of first, which knows no id: one that ended in this millisecond is older.
            Some(turn) if stamp.0 <= turn.began.0 => turn.began = turn.began.clone().max(stamp),
            Some(_) => {
                // An interrupt from before the restart is void, and one sent before this start would have been too.
                if self.stop.as_ref().is_some_and(|s| s.met) {
                    self.interrupt_turn(out);
                }
                self.activity(out, Some("requesting"), now);
            }
        }
    }

    /// A turn ended at `stamp`, by its event or its row, which is not older than any end known.
    pub(super) fn over(&mut self, out: &mut Out, stamp: Stamp, outcome: Outcome, now: i64) {
        self.ended = stamp;
        self.owed = self.owed.take().filter(|o| o.turn.began >= self.ended);
        let known = self.turn.as_ref().is_some_and(|t| t.began < self.ended);
        if let Outcome::Failed(error) = &outcome {
            self.not_reached(error, known);
        }
        if known {
            self.end_turn(out, &outcome, now);
        }
    }

    pub(super) fn end_turn(&mut self, out: &mut Out, outcome: &Outcome, now: i64) {
        let Some(turn) = self.turn.take() else { return };
        // The service calls a turn a success whose compaction failed, which is so only where it did something else too.
        let did_more = !self.stream.is_empty() || turn.prompts.iter().any(|t| !turn.failed.contains_key(&t.message));
        self.family.remember(turn.jobs.iter().map(String::as_str), turn.owner);
        self.close_turn_cards(out);
        self.stream.end(out);
        let prompts: Vec<PromptId> = turn.prompts.iter().map(|t| t.prompt.clone()).collect();
        let error = match outcome {
            Outcome::Failed(error) => Some(error.clone()),
            _ => turn.failed.values().next_back().filter(|_| !did_more).cloned(),
        };
        if did_more {
            out.events.extend(turn.failed.values().map(not_compacted));
        }
        if let Some(error) = &error {
            let texts = turn.prompts.iter().map(|t| t.text.clone()).collect();
            out.events.push(ChatEvent::Failure { failure: failure(error, prompts.clone(), texts, now) });
        }
        // No longer this turn's: what the service does with them now starts the next one, or gives them back.
        out.events.extend(self.ours.iter().filter(|s| s.post != 0).map(|s| stage(&s.prompt, PromptStage::Sending)));
        let interrupted = matches!(outcome, Outcome::Interrupted);
        out.events.push(ChatEvent::TurnEnded { ok: error.is_none(), interrupted, local: false, text: turn.answer });
        if let Some(stop) = &mut self.stop {
            out.events.extend(std::mem::take(&mut stop.cancelled).iter().map(|p| stage(p, PromptStage::Cancelled)));
            (stop.told, stop.met, stop.unsent) = (true, false, 0);
        }
        out.events.extend(prompts.iter().map(|p| stage(p, PromptStage::Completed)));
        if interrupted && self.stop.is_none() {
            // Somebody else stopped it. What waits would run with whatever wakes the session next.
            self.park(out, |_| true, now);
        }
        self.idle_if_done(out, now);
    }

    /// A compaction failed, as its event or its row says in `data`. An automatic one fails the turn itself, one that was
    /// stopped is the Stop's, and one that is another client's alone is not told of.
    pub(super) fn compaction_failed(&mut self, message: &str, data: &Value) {
        let asked = str_at(data, "reason") == Some("manual") && str_at(&data["error"], "type") != Some("aborted");
        if let Some(turn) = self.turn.as_mut().filter(|t| asked && t.prompts.iter().any(|p| p.message == message)) {
            turn.failed.insert(message.to_owned(), data["error"].clone());
        }
    }

    /// `Run Idle`, once no turn runs and none is to start for a prompt of ours.
    pub(super) fn idle_if_done(&mut self, out: &mut Out, now: i64) {
        if self.turn.is_none() && self.ours.is_empty() {
            self.stop = None;
            out.events.push(ChatEvent::Run { run: RunState::Idle });
            self.activity(out, None, now);
        }
    }

    /// The user's Stop. Prompts nobody was given yet never go out.
    pub(super) fn interrupt(&mut self, out: &mut Out, now: i64) {
        let mut unsent: Vec<PromptId> = self.take_unsent().into_iter().map(|s| s.prompt).collect();
        self.held.retain(|input| match input {
            crate::driver::DriverInput::Prompt { prompt, .. } => {
                unsent.push(prompt.clone());
                false
            }
            _ => true,
        });
        if self.conn == Conn::Up {
            // Nobody's prompt wants to know any more; a resync still does.
            self.who = None;
        }
        if let Some(stop) = &mut self.stop {
            stop.unsent += unsent.len();
            stop.cancelled.extend(unsent);
            return;
        }
        let met = self.turn.is_some();
        // With nothing to stop and nothing let go there is no end to tell of.
        let told = !met && self.ours.is_empty() && unsent.is_empty();
        self.stop = Some(Stop { sent: false, met, told, unsent: unsent.len(), cancelled: unsent });
        match self.conn {
            Conn::Down { stopped: true } => self.give_up(out, now),
            Conn::Up if met || !self.ours.is_empty() => self.enact_stop(out, now),
            _ => {}
        }
        self.settle_stop(out, now);
    }

    /// In this order, which the calls keep: what waits is taken back, then the turn is stopped, then looked at. A turn
    /// stopped first would take what waits.
    pub(super) fn enact_stop(&mut self, out: &mut Out, now: i64) {
        self.take_back(out);
        // With none open yet one may have begun for what was just taken back.
        if self.turn.is_none() || self.stop.as_ref().is_some_and(|s| s.met) {
            self.interrupt_turn(out);
        }
        self.look(out, now);
    }

    pub(super) fn interrupt_turn(&mut self, out: &mut Out) {
        self.call(out, api::interrupt(&self.session), For::Interrupt);
        if let Some(stop) = &mut self.stop {
            stop.sent = true;
        }
    }

    pub(super) fn interrupt_owed(&mut self, out: &mut Out, now: i64) {
        self.call(out, api::interrupt(&self.session), For::Interrupt);
        if let Some(owed) = &mut self.owed {
            owed.sent_ms = Some(now);
        }
    }

    pub(super) fn interrupt_answered(&mut self, ok: bool, body: &Value) {
        if !ok {
            return self.interrupt_lost();
        }
        let resumed_by = self.synced_ms + super::calls::ms(crate::timing::OPENCODE_LOOK);
        if body["interrupted"] == false
            && let Some(owed) = &mut self.owed
        {
            owed.missed |= owed.sent_ms.take().is_some_and(|sent| sent >= resumed_by);
        }
    }

    pub(super) fn interrupt_lost(&mut self) {
        if let Some(stop) = &mut self.stop {
            stop.sent = false;
        }
        if let Some(owed) = &mut self.owed {
            owed.sent_ms = None;
        }
    }

    /// Ends a Stop once all it reached has ended.
    pub(super) fn settle_stop(&mut self, out: &mut Out, now: i64) {
        let Some(stop) = &mut self.stop else { return };
        if !self.ours.is_empty() || (self.turn.is_some() && stop.met) {
            return;
        }
        let Some(stop) = self.stop.take() else { return };
        if self.turn.is_none() && !stop.told {
            out.events.push(ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text: None });
        }
        out.events.extend(stop.cancelled.iter().map(|p| stage(p, PromptStage::Cancelled)));
        self.idle_if_done(out, now);
    }

    /// A Stop while the service is stopped: nothing runs, so it settles at once. The service's next run resumes the
    /// turn, which is then stopped before anything else.
    pub(super) fn give_up(&mut self, out: &mut Out, now: i64) {
        let turn = self.turn.clone();
        for sent in std::mem::take(&mut self.ours) {
            self.note_command(&sent, now);
            if !sent.message.is_empty() {
                self.returned.insert(sent.message, sent.prompt.clone());
            }
            self.cancel(out, sent.prompt, None);
        }
        self.end_turn(out, &Outcome::Interrupted, now);
        self.settle_stop(out, now);
        self.owed = turn.map(Owed::new).or(self.owed.take());
    }

    /// Whose the turn is, now that it was given something of `owner`'s.
    pub(super) fn own(&mut self, owner: Owner) {
        if let Some(known) = self.turn.as_mut().map(|t| &mut t.owner).or(self.owed.as_mut().map(|o| &mut o.turn.owner)) {
            *known = (*known).max(owner);
        }
    }

    /// Closing: a turn that proves ours is ended, once.
    pub(super) fn leave_turn(&mut self, out: &mut Out) {
        if let Some(turn) = self.turn.as_mut().filter(|t| self.closing && t.owner == Owner::Ours && !t.left) {
            turn.left = true;
            self.interrupt_turn(out);
        }
    }

    /// The service is going down or gone, and its next run resumes the turn.
    pub(super) fn paused(&mut self, out: &mut Out, now: i64) {
        if self.turn.is_none() {
            return;
        }
        let cause = if self.conn == (Conn::Down { stopped: true }) { "service_stopped" } else { "service_restarting" };
        let activity = ccm_domain::backend::chat::Activity {
            label: Some("retrying".into()),
            since_ms: Some(now),
            retry_cause: Some(cause.into()),
            tokens: self.turn.as_ref().map(|t| t.tokens).filter(|t| *t > 0),
            ..Default::default()
        };
        out.events.push(ChatEvent::Activity { activity });
    }
}

/// What the user reads of a compaction that failed in a turn which did more than that.
fn not_compacted(error: &Value) -> ChatEvent {
    ChatEvent::Refused { what: "compact".into(), reason: format!("The conversation was not compacted: {}", error_message(error)) }
}

/// What the user reads of the service's structured `error`.
pub(super) fn error_message(error: &Value) -> &str {
    str_at(error, "message").filter(|m| !m.is_empty()).unwrap_or("the turn failed")
}

/// The failure the notice reads, from the service's structured error.
fn failure(error: &Value, prompts: Vec<PromptId>, texts: Vec<String>, now: i64) -> TurnFailure {
    let cause = str_at(error, "type").unwrap_or_default();
    let kind = match cause {
        "provider.auth" => "authentication_failed",
        "provider.quota"
        | "provider.rate-limit"
        | "provider.free-limit"
        | "provider.go-limit"
        | "provider.go-access"
        | "provider.go-active"
        | "provider.budget-limit"
        | "provider.model-budget-limit" => "rate_limit",
        "provider.internal" | "provider.transport" => "server_error",
        _ => "invalid_request",
    };
    let resets_at = error["retryAfterMs"].as_i64().filter(|_| kind == "rate_limit").map(|wait| (now + wait) / 1000);
    TurnFailure {
        kind: kind.to_owned(),
        status: error["status"].as_u64().and_then(|s| u16::try_from(s).ok()),
        message: error_message(error).to_owned(),
        resets_at,
        action_url: None,
        prompts,
        texts,
        stop_reason: (cause == "provider.content-filter").then(|| "refusal".to_owned()),
        limit: None,
    }
}

/// Why a retry waits, as the activity row names it.
pub(super) fn retry_cause(error: &Value) -> &'static str {
    match str_at(error, "type") {
        Some("provider.internal") => "server",
        Some("provider.rate-limit") => "rate_limited",
        Some("provider.transport") => "unreachable",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_failure_is_named_as_the_notice_reads_it() {
        let named = |cause: &str| {
            failure(&json!({"type": cause, "message": "m", "status": 429, "retryAfterMs": 5000}), Vec::new(), Vec::new(), 1000)
        };
        let kinds = [
            ("provider.auth", "authentication_failed"),
            ("provider.quota", "rate_limit"),
            ("provider.rate-limit", "rate_limit"),
            ("provider.go-limit", "rate_limit"),
            ("provider.internal", "server_error"),
            ("provider.transport", "server_error"),
            ("provider.no-route", "invalid_request"),
            ("empty-response", "invalid_request"),
        ];
        for (cause, kind) in kinds {
            let failure = named(cause);
            assert_eq!((failure.kind.as_str(), failure.status, failure.stop_reason), (kind, Some(429), None), "{cause}");
            assert_eq!(failure.resets_at, (kind == "rate_limit").then_some(6), "{cause}");
        }
        assert_eq!(named("provider.content-filter").stop_reason.as_deref(), Some("refusal"));
        assert_eq!(failure(&Value::Null, Vec::new(), Vec::new(), 0).message, "the turn failed");
    }
}
