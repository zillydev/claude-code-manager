//! The turn's frame: `turn/start`'s reply naming the turn, `turn/started`, token usage, `error` and `turn/completed`.
//! A failed turn says so twice (`error`, then `turn/completed` with `status: "failed"` and the same error); the user
//! sees it once.

use ccm_domain::backend::chat::{ChatEvent, PromptId, PromptStage, RunState, TurnFailure};
use serde_json::Value;

use super::queue::Row;
use super::{Output, Translator, stage};
use crate::codex::rpc::RpcError;
use crate::util::str_at;

/// The running turn.
#[derive(Debug)]
pub(in crate::codex) struct Turn {
    /// Codex's turn id, once `turn/start` answered (or `turn/started` came first).
    pub(super) id: Option<String>,
    /// The prompts it took and their texts, oldest first.
    pub(super) prompts: Vec<(PromptId, String)>,
    /// Prompts `turn/steer` handed it that Codex has not shown as a `userMessage` yet: a turn that ends without
    /// showing one never ran it.
    pub(super) steered: Vec<(PromptId, String)>,
    /// Its last final answer.
    pub(super) answer: Option<String>,
    /// Its failure was reported.
    pub(super) failed: bool,
    /// A Stop asked for `turn/interrupt`: sent as soon as the turn has an id.
    pub(super) interrupting: bool,
    /// Output tokens over its responses.
    pub(super) tokens: u64,
    /// Steers sent before `turn/start` named the turn: each goes as `turn/steer` once it has an id.
    pub(super) waiting: Vec<Row>,
    /// Its stop makes way for an Interrupt's prompt: Codex's queue stays paused until that prompt's turn ends.
    pub(super) hold_queue: bool,
    /// An Interrupt's prompt started it with another still to follow: the queue stays paused past its end.
    pub(super) ahead: bool,
}

impl Turn {
    pub(super) fn new(id: Option<String>, prompts: Vec<(PromptId, String)>) -> Turn {
        Turn {
            id,
            prompts,
            steered: Vec::new(),
            answer: None,
            failed: false,
            interrupting: false,
            tokens: 0,
            waiting: Vec::new(),
            hold_queue: false,
            ahead: false,
        }
    }

    fn ids(&self) -> Vec<PromptId> {
        self.prompts.iter().map(|(p, _)| p.clone()).collect()
    }

    fn texts(&self) -> Vec<String> {
        self.prompts.iter().map(|(_, t)| t.clone()).collect()
    }

    /// Whether `params` (a notification's) speak of this turn: by its id, or any turn while `turn/start` is unanswered.
    fn is(&self, params: &Value) -> bool {
        let named = str_at(params, "turnId").or_else(|| params.pointer("/turn/id").and_then(Value::as_str));
        match (&self.id, named) {
            (Some(id), Some(named)) => id == named,
            _ => true,
        }
    }
}

impl Translator {
    /// `turn/start` answered: the turn has its id (a Stop waiting for it goes now), or Codex refused it.
    pub(super) fn turn_started(&mut self, out: &mut Output, outcome: Result<Value, RpcError>) {
        let Some(turn) = self.turn.as_mut() else { return };
        match outcome {
            Ok(result) => {
                if turn.id.is_none() {
                    turn.id = result.pointer("/turn/id").and_then(Value::as_str).map(str::to_owned);
                }
                self.stop_if_asked(out);
                self.steer_waiting(out);
            }
            Err(err) => {
                let Some(turn) = self.turn.take() else { return };
                let ahead = turn.ahead;
                out.events.push(failure("invalid_request", None, err.message, turn.ids(), turn.texts()));
                out.events.push(ChatEvent::TurnEnded { ok: false, interrupted: false, local: false, text: None });
                // Codex wrote nothing of a turn it refused: the notice's Edit gives the text back, and its steers go back.
                out.events.extend(turn.ids().into_iter().map(|p| stage(p, PromptStage::Cancelled)));
                out.events.extend(turn.waiting.into_iter().map(|r| stage(r.prompt, PromptStage::Cancelled)));
                out.events.push(ChatEvent::Run { run: RunState::Idle });
                self.activity(out, None, 0);
                // An Interrupt's turn Codex refused never runs: the queue it paused runs, unless another is to follow.
                if !ahead
                    && std::mem::take(&mut self.queued.paused)
                    && let Some(thread) = self.thread.clone()
                {
                    self.start_queue(out, &thread);
                }
            }
        }
    }

    /// A Stop that came before the turn had an id is sent once it has one.
    fn stop_if_asked(&mut self, out: &mut Output) {
        let Some(turn) = self.turn.as_mut().filter(|t| t.interrupting && t.id.is_some()) else { return };
        turn.interrupting = false;
        if let Some(thread) = self.thread.clone() {
            self.interrupt(out, &thread);
        }
    }

    /// `turn/started`: names a turn `turn/start` has not answered for yet; a turn Codex started on its own runs too.
    pub(super) fn turn_running(&mut self, out: &mut Output, params: &Value, now_ms: i64) {
        let id = params.pointer("/turn/id").and_then(Value::as_str).map(str::to_owned);
        match self.turn.as_mut() {
            Some(turn) if turn.id.is_none() => {
                turn.id = id;
                self.stop_if_asked(out);
                self.steer_waiting(out);
            }
            Some(_) => {}
            None => {
                self.turn = Some(Turn::new(id, Vec::new()));
                self.stream.reset();
                out.events.push(ChatEvent::Run { run: RunState::Running });
                self.activity(out, Some("requesting"), now_ms);
            }
        }
    }

    /// `thread/tokenUsage/updated`: the turn's output tokens so far, on the activity row.
    pub(super) fn usage(&mut self, out: &mut Output, params: &Value, now_ms: i64) {
        let Some(turn) = self.turn.as_mut().filter(|t| t.is(params)) else { return };
        turn.tokens += params.pointer("/tokenUsage/last/outputTokens").and_then(Value::as_u64).unwrap_or(0);
        let label = self.stream.label().to_owned();
        self.activity(out, Some(&label), now_ms);
    }

    /// `error`: one that Codex retries keeps the turn running; any other is the turn's failure, reported once.
    pub(super) fn error(&mut self, out: &mut Output, params: &Value, now_ms: i64) {
        let Some(turn) = self.turn.as_mut().filter(|t| t.is(params)) else { return };
        let error = params.get("error").unwrap_or(&Value::Null);
        if params.get("willRetry").and_then(Value::as_bool) == Some(true) {
            let cause = classify(error.get("codexErrorInfo")).0;
            let activity = ccm_domain::backend::chat::Activity {
                label: Some("retrying".into()),
                since_ms: Some(now_ms),
                retry_cause: Some(retry_cause(cause).into()),
                tokens: Some(turn.tokens).filter(|t| *t > 0),
                ..Default::default()
            };
            out.events.push(ChatEvent::Activity { activity });
            return;
        }
        if !turn.failed {
            turn.failed = true;
            out.events.push(turn_failure(error, turn));
        }
    }

    /// `turn/completed`: the turn ended as its `status` says; a failure `error` did not report is reported now.
    pub(super) fn turn_completed(&mut self, out: &mut Output, params: &Value) {
        if !self.turn.as_ref().is_some_and(|t| t.is(params)) {
            return;
        }
        let Some(turn) = self.turn.take() else { return };
        let status = params.pointer("/turn/status").and_then(Value::as_str).unwrap_or("completed");
        let (ok, interrupted) = match status {
            "interrupted" => (true, true),
            "failed" => {
                if !turn.failed {
                    out.events.push(turn_failure(params.pointer("/turn/error").unwrap_or(&Value::Null), &turn));
                }
                (false, false)
            }
            _ => (true, false),
        };
        self.drop_turn_asks(out);
        self.end_stream(out);
        // No longer the turn's: Codex's answer to it, still to come, says whether it ran, was dropped or starts a turn.
        out.events.extend(self.unanswered_steers().map(|p| stage(p, PromptStage::Sending)));
        out.events.push(ChatEvent::TurnEnded { ok, interrupted, local: false, text: turn.answer.clone() });
        // Codex wrote each prompt as its turn began, a stopped or failed turn's too.
        out.events.extend(turn.ids().into_iter().map(|p| stage(p, PromptStage::Completed)));
        // A steer Codex took as pending input but never showed in the turn was dropped with it: it goes back to the box.
        let dropped = turn.steered.into_iter().map(|(p, _)| p).chain(turn.waiting.into_iter().map(|r| r.prompt));
        out.events.extend(dropped.map(|p| stage(p, PromptStage::Cancelled)));
        out.events.push(ChatEvent::Run { run: RunState::Idle });
        self.activity(out, None, 0);
        if let Some(source) = self.title.turn_ended() {
            self.ask_title(out, source);
        }
        // A stop pauses Codex's queue; what waits runs next, as after any other turn, unless the stop made way for an
        // Interrupt's prompt: the queue then runs after that prompt's turn, and after the last one's when several follow.
        let hold = interrupted && turn.hold_queue;
        let resume = match (interrupted, turn.ahead) {
            (true, _) => !hold,
            (false, true) => false,
            (false, false) => std::mem::take(&mut self.queued.paused),
        };
        self.queued.paused |= hold;
        if resume && let Some(thread) = self.thread.clone() {
            self.start_queue(out, &thread);
        }
    }
}

fn turn_failure(error: &Value, turn: &Turn) -> ChatEvent {
    let (kind, status) = classify(error.get("codexErrorInfo"));
    let message = str_at(error, "message").filter(|m| !m.is_empty()).unwrap_or("the turn failed").to_owned();
    failure(&kind, status, message, turn.ids(), turn.texts())
}

/// The failure kind the notice reads, and an HTTP status where Codex gave one, from `codexErrorInfo`: a string
/// (`unauthorized`) or an object naming one variant (`{"httpConnectionFailed": {"httpStatusCode": 502}}`). A variant
/// with no kind of the client's keeps its own name.
pub(super) fn classify(info: Option<&Value>) -> (String, Option<u16>) {
    let (variant, detail) = match info {
        Some(Value::String(s)) => (s.as_str(), None),
        Some(Value::Object(m)) => match m.iter().next() {
            Some((k, v)) => (k.as_str(), Some(v)),
            None => ("", None),
        },
        _ => ("", None),
    };
    let status = detail.and_then(|d| d.get("httpStatusCode")).and_then(Value::as_u64).and_then(|s| u16::try_from(s).ok());
    let kind = match variant {
        "unauthorized" => "authentication_failed",
        "rateLimitExceeded"
        | "usageLimitExceeded"
        | "sessionBudgetExceeded"
        | "apiKeySpendLimitExceeded"
        | "projectSpendLimitExceeded"
        | "organizationSpendLimitExceeded"
        | "gatewaySpendLimitExceeded" => "rate_limit",
        "serverOverloaded" | "flexUnavailable" | "policyCapacityUnavailable" => "overloaded",
        "internalServerError" | "httpConnectionFailed" | "responseStreamConnectionFailed" | "responseStreamDisconnected" => "server_error",
        "badRequest" | "contextWindowExceeded" | "modelNotFound" | "sandboxError" => "invalid_request",
        "" => "server_error",
        other => other,
    };
    (kind.to_owned(), status)
}

/// Why a retry waits, as the activity row names it.
fn retry_cause(kind: String) -> &'static str {
    match kind.as_str() {
        "server_error" | "overloaded" => "server",
        "rate_limit" => "rate_limited",
        _ => "other",
    }
}

pub(in crate::codex) fn failure(kind: &str, status: Option<u16>, message: String, prompts: Vec<PromptId>, texts: Vec<String>) -> ChatEvent {
    let failure = TurnFailure {
        kind: kind.into(),
        status,
        message,
        resets_at: None,
        action_url: None,
        prompts,
        texts,
        stop_reason: None,
        limit: None,
    };
    ChatEvent::Failure { failure }
}
