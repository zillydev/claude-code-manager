//! Prompts sent while a turn runs: each waits on the thread's own queue (`thread/queue/add`), which Codex starts as a
//! new turn when the running one completes. A withdraw takes a row back (`thread/queue/delete`); one Codex already
//! started answers `deleted: false`, and the turn it drained into carries it. Send now steers every waiting row into
//! the running turn, oldest first: each is taken off the queue, then sent with `turn/steer`. A steer Codex refuses
//! because the turn cannot be steered goes back on the queue; one that names a turn that just ended starts its own.
//! A stopped turn leaves the queue paused, so it is started at once (`thread/queue/start`), as Claude's runs next; so
//! is a row Codex names only after its turn ended.
//!
//! The queue outlives the process: the rows this connection added are taken off before the CLI ends (the host returns
//! their prompts to the box), and on a resumed thread the rows naming a prompt the host handed back since
//! (`DriverSpec::returned`, a CLI or the app that crashed) are taken off too, once every page is listed: a page's cursor
//! counts rows, so a delete before the next page would move rows past it. Every other row, another client's, stays and
//! runs as Codex starts it. A CLI
//! with no `thread/queue/*` says so in `ChatInfo::mid_turn`, and the host holds what is sent mid-turn until the turn
//! ends.

use std::collections::VecDeque;

use ccm_domain::backend::chat::{ChatEvent, ImageAttachment, PromptId, PromptStage, RunState};
use serde_json::{Value, json};

use super::{Output, Pending, Translator, input_items, stage};
use crate::codex::rpc::{METHOD_NOT_FOUND, RpcError};

/// A prompt on the thread's queue, or on its way there.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub(super) prompt: PromptId,
    pub(super) text: String,
    pub(super) images: Vec<ImageAttachment>,
    /// Codex's `queuedSubmission.id`, once `thread/queue/add` answered.
    submission: Option<String>,
    /// A withdraw waits for the row's id, or its delete is in flight.
    withdrawing: bool,
}

/// Why a row is being taken off the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unqueue {
    /// The user took it back: it returns to the box once deleted.
    Withdraw,
    /// Send now: it is steered into the running turn once deleted.
    Steer,
    /// The host is ending (it returned the prompt to the box), or the host handed it back since a process that ended
    /// queued it: it must never run.
    Drop,
}

/// The queue's state on the translator.
#[derive(Debug, Default)]
pub(super) struct Queued {
    /// Rows on the thread's queue, oldest first.
    rows: Vec<Row>,
    /// Rows Send now takes off the queue to steer, oldest first; the head's delete is in flight while `unqueuing`.
    steering: VecDeque<Row>,
    unqueuing: bool,
    /// Deletes in flight that the CLI must hear before it ends.
    dropping: usize,
    /// `thread/queue/start` is on its way: a prompt sent now waits behind what it starts.
    starting: bool,
    /// The CLI has no `thread/queue/*`.
    pub(super) missing: bool,
    /// The rows naming a handed-back prompt that the pages of a resumed thread's queue listed so far, with their ids.
    taking: Vec<(PromptId, String)>,
    /// The prompts of ours Codex showed as a `userMessage` lately, newest last, each with the item id once complete: a
    /// steer's reply can come after its prompt is shown, even after its turn ended.
    shown: VecDeque<(String, Option<String>)>,
}

/// How many shown prompts are remembered.
const SHOWN: usize = 64;

impl Queued {
    /// Something waits on the queue or is being taken off it: a new prompt goes behind it.
    pub(super) fn busy(&self) -> bool {
        !self.rows.is_empty() || !self.steering.is_empty() || self.starting
    }

    /// No delete the CLI must hear before it ends is in flight.
    pub(super) fn closed_clean(&self) -> bool {
        self.dropping == 0
    }
}

/// Whether Codex refused `err` because it has no such method (an older CLI, or one without the experimental API).
fn unsupported(err: &RpcError) -> bool {
    err.code == METHOD_NOT_FOUND || err.message.contains("experimental")
}

/// A steer refused because the running turn (a review, a compaction) takes none.
fn not_steerable(err: &RpcError) -> bool {
    let named = |v: &Value| v.to_string().contains("activeTurnNotSteerable");
    err.data.as_ref().is_some_and(named) || err.message.contains("activeTurnNotSteerable") || err.message.contains("not steerable")
}

/// A steer naming a turn that is no longer running: another is active (`expected active turn id … but found …`), or
/// none is (`no active turn to steer`).
fn stale(err: &RpcError) -> bool {
    err.message.contains("expected active turn id") || err.message.contains("no active turn")
}

impl Translator {
    /// `prompt` waits on the thread's queue behind the running turn (or behind rows already waiting).
    pub(super) fn enqueue(&mut self, out: &mut Output, thread: &str, prompt: PromptId, text: String, images: Vec<ImageAttachment>) {
        let row = Row { prompt, text, images, submission: None, withdrawing: false };
        self.queue_add(out, thread, &row);
        self.queued.rows.push(row);
    }

    fn queue_add(&mut self, out: &mut Output, thread: &str, row: &Row) {
        let params = json!({"threadId": thread, "clientUserMessageId": row.prompt.0, "input": input_items(&row.text, &row.images)});
        self.request(out, "thread/queue/add", params, Pending::QueueAdd(row.prompt.clone()));
    }

    /// `thread/queue/add` answered: the row waits under Codex's id, or Codex refused it and it goes back to the box.
    pub(super) fn queue_added(&mut self, out: &mut Output, prompt: &PromptId, outcome: Result<Value, RpcError>) {
        let Some(at) = self.queued.rows.iter().position(|r| &r.prompt == prompt) else { return };
        match outcome {
            Ok(result) => {
                let submission = result.pointer("/queuedSubmission/id").and_then(Value::as_str).map(str::to_owned);
                let row = &mut self.queued.rows[at];
                row.submission = submission;
                if row.withdrawing {
                    row.withdrawing = false;
                    let prompt = row.prompt.clone();
                    return self.withdraw(out, &prompt);
                }
                out.events.push(stage(prompt.clone(), PromptStage::Queued));
                // The turn it waited behind ended before Codex named it: a stop paused the queue, or Codex held the row
                // only after its drain, so nothing starts it but the client. Codex refuses the start if it drains first.
                if self.turn.is_none()
                    && let Some(thread) = self.thread.clone()
                {
                    self.start_queue(out, &thread);
                }
            }
            Err(err) => {
                let row = self.queued.rows.remove(at);
                if unsupported(&err) {
                    self.no_queue(out);
                }
                // The user took it back while the add was out: it goes back as a withdraw would.
                if row.withdrawing {
                    return out.events.push(stage(row.prompt, PromptStage::Cancelled));
                }
                // Nothing runs any more: the prompt is the next turn after all.
                if self.turn.is_none()
                    && !self.queued.busy()
                    && let Some(thread) = self.thread.clone()
                {
                    return self.start_turn(out, &thread, row.prompt, row.text, &row.images);
                }
                out.events.push(stage(row.prompt, PromptStage::Cancelled));
                out.events.push(ChatEvent::Refused { what: "queue".into(), reason: err.to_string() });
            }
        }
    }

    /// The CLI has no `thread/queue/*`: its `Info` says it takes nothing mid-turn.
    fn no_queue(&mut self, out: &mut Output) {
        if self.queued.missing {
            return;
        }
        self.queued.missing = true;
        self.info.mid_turn = Some(false);
        if self.announced {
            out.events.push(ChatEvent::Info { info: self.info.clone() });
        }
    }

    /// Takes `prompt` back wherever it waits: on the queue (its id may still be on its way, as for a row queued again
    /// after a refused steer), taken off it to steer, or in a steer Codex has not answered, which returns it if refused.
    pub(super) fn withdraw(&mut self, out: &mut Output, prompt: &PromptId) {
        let Some(thread) = self.thread.clone() else { return };
        if let Some(row) = self.queued.rows.iter_mut().find(|r| &r.prompt == prompt) {
            row.withdrawing = true;
            if let Some(submission) = row.submission.clone() {
                self.unqueue(out, &thread, &submission, prompt.clone(), Unqueue::Withdraw);
            }
            return;
        }
        let steering = self.queued.steering.iter_mut();
        let flying = self.pending.values_mut().filter_map(|p| if let Pending::Steer(row, _) = p { Some(&mut **row) } else { None });
        if let Some(row) = steering.chain(flying).find(|r| &r.prompt == prompt) {
            row.withdrawing = true;
        }
    }

    fn unqueue(&mut self, out: &mut Output, thread: &str, submission: &str, prompt: PromptId, why: Unqueue) {
        if why == Unqueue::Drop {
            self.queued.dropping += 1;
        }
        let params = json!({"threadId": thread, "queuedSubmissionId": submission});
        self.request(out, "thread/queue/delete", params, Pending::QueueDelete(prompt, why));
    }

    /// `thread/queue/delete` answered. `deleted: false` means Codex already started the row: the turn it drained into
    /// carries its prompt.
    pub(super) fn queue_deleted(&mut self, out: &mut Output, prompt: PromptId, why: Unqueue, outcome: Result<Value, RpcError>) {
        let deleted = outcome.as_ref().ok().and_then(|r| r.get("deleted")).and_then(Value::as_bool) == Some(true);
        match why {
            Unqueue::Drop => {
                self.queued.dropping = self.queued.dropping.saturating_sub(1);
                if outcome.is_ok() {
                    self.returned_left.retain(|p| *p != prompt);
                }
            }
            Unqueue::Withdraw => {
                let at = self.queued.rows.iter().position(|r| r.prompt == prompt);
                match (at, outcome) {
                    (Some(at), Ok(_)) if deleted => {
                        self.queued.rows.remove(at);
                        out.events.push(stage(prompt, PromptStage::Cancelled));
                    }
                    (Some(at), Err(err)) => {
                        self.queued.rows[at].withdrawing = false;
                        out.events.push(ChatEvent::Refused { what: "withdraw".into(), reason: err.to_string() });
                    }
                    _ => {}
                }
            }
            Unqueue::Steer => {
                self.queued.unqueuing = false;
                let head = self.queued.steering.front().is_some_and(|r| r.prompt == prompt);
                if head && let Some(row) = self.queued.steering.pop_front() {
                    match outcome {
                        Ok(_) if deleted && row.withdrawing => out.events.push(stage(row.prompt, PromptStage::Cancelled)),
                        Ok(_) if deleted => self.steer(out, row, false),
                        // Already drained into a turn, which adopts it.
                        Ok(_) => self.queued.rows.push(row),
                        Err(err) => {
                            out.events.push(ChatEvent::Refused { what: "send now".into(), reason: err.to_string() });
                            self.queued.rows.push(row);
                        }
                    }
                }
                self.next_steer(out);
            }
        }
    }

    /// Send now: every row waiting steers into the running turn, oldest first. With no turn running, Codex starts the
    /// oldest as one; before `turn/start` names the turn, the steer waits for its id.
    pub(super) fn send_now(&mut self, out: &mut Output, thread: &str) {
        if !self.queued.rows.iter().any(|r| r.submission.is_some() && !r.withdrawing) {
            return;
        }
        match self.turn.as_mut() {
            Some(turn) if turn.id.is_none() => turn.steer_asked = true,
            Some(_) => {
                let (ready, rest) =
                    std::mem::take(&mut self.queued.rows).into_iter().partition(|r| r.submission.is_some() && !r.withdrawing);
                self.queued.rows = rest;
                self.queued.steering.extend::<Vec<Row>>(ready);
                self.next_steer(out);
            }
            None => self.start_queue(out, thread),
        }
    }

    /// Takes the next row to steer off the queue.
    fn next_steer(&mut self, out: &mut Output) {
        if self.queued.unqueuing {
            return;
        }
        let (Some(thread), Some(row)) = (self.thread.clone(), self.queued.steering.front()) else { return };
        let (Some(submission), prompt) = (row.submission.clone(), row.prompt.clone()) else { return };
        self.queued.unqueuing = true;
        self.unqueue(out, &thread, &submission, prompt, Unqueue::Steer);
    }

    /// `row`, off the queue, joins the running turn; with none running it starts its own.
    fn steer(&mut self, out: &mut Output, row: Row, retried: bool) {
        let Some(thread) = self.thread.clone() else { return };
        let Some(turn) = self.turn.as_ref().and_then(|t| t.id.clone()) else {
            return self.start_turn(out, &thread, row.prompt, row.text, &row.images);
        };
        let params = json!({
            "threadId": thread,
            "expectedTurnId": turn,
            "input": input_items(&row.text, &row.images),
            "clientUserMessageId": row.prompt.0,
        });
        self.request(out, "turn/steer", params, Pending::Steer(Box::new(row), retried));
    }

    /// `turn/steer` answered: Codex holds the prompt as the running turn's pending input, taken once it shows it as a
    /// `userMessage` (already, or later); otherwise it goes where Codex's refusal says.
    pub(super) fn steered(&mut self, out: &mut Output, row: Row, retried: bool, outcome: Result<Value, RpcError>) {
        let err = match outcome {
            Ok(_) => {
                let shown = self.queued.shown.iter().find(|(c, _)| *c == row.prompt.0).map(|(_, item)| item.clone());
                match (self.turn.as_mut(), shown) {
                    (Some(turn), Some(item)) => {
                        turn.prompts.push((row.prompt.clone(), row.text));
                        out.events.push(stage(row.prompt.clone(), PromptStage::Steered));
                        if let Some(uuid) = item {
                            out.events.push(ChatEvent::PromptSettled { prompt: row.prompt, uuid });
                        }
                    }
                    (Some(turn), None) => turn.steered.push((row.prompt, row.text)),
                    // The turn it steered ended before the reply: it ran in it, or was dropped with it.
                    (None, Some(_)) => out.events.push(stage(row.prompt, PromptStage::Completed)),
                    (None, None) => out.events.push(stage(row.prompt, PromptStage::Cancelled)),
                }
                return;
            }
            Err(err) => err,
        };
        let Some(thread) = self.thread.clone() else { return };
        if row.withdrawing {
            // Withdrawn while Codex weighed the steer, which it refused: it goes back rather than anywhere else.
            out.events.push(stage(row.prompt, PromptStage::Cancelled));
        } else if not_steerable(&err) {
            self.requeue(out, &thread, row);
        } else if stale(&err) && !retried && self.turn.as_ref().is_some_and(|t| t.id.is_some()) {
            self.steer(out, row, true);
        } else if stale(&err) && self.turn.is_none() {
            self.start_turn(out, &thread, row.prompt, row.text, &row.images);
        } else if stale(&err) {
            self.requeue(out, &thread, row);
        } else {
            out.events.push(stage(row.prompt, PromptStage::Cancelled));
            out.events.push(ChatEvent::Refused { what: "send now".into(), reason: err.to_string() });
        }
    }

    /// `row`, whose steer Codex refused, waits on the queue again under the id the new `thread/queue/add` names.
    fn requeue(&mut self, out: &mut Output, thread: &str, mut row: Row) {
        row.submission = None;
        self.queue_add(out, thread, &row);
        self.queued.rows.push(row);
    }

    /// The running turn's id is known: a Send now that waited for it steers now.
    pub(super) fn steer_if_asked(&mut self, out: &mut Output) {
        let Some(turn) = self.turn.as_mut().filter(|t| t.steer_asked && t.id.is_some()) else { return };
        turn.steer_asked = false;
        if let Some(thread) = self.thread.clone() {
            self.send_now(out, &thread);
        }
    }

    /// Codex starts the oldest waiting row as a turn (after a Stop, which leaves its queue paused).
    pub(super) fn start_queue(&mut self, out: &mut Output, thread: &str) {
        if self.queued.starting || self.queued.missing || !self.queued.rows.iter().any(|r| r.submission.is_some()) {
            return;
        }
        self.queued.starting = true;
        self.request(out, "thread/queue/start", json!({"threadId": thread}), Pending::QueueStart);
    }

    /// `thread/queue/start` answered; a refusal means a turn already runs or starts, which drains the queue after it.
    pub(super) fn queue_started(&mut self) {
        self.queued.starting = false;
    }

    /// Codex showed `client`'s prompt as a `userMessage` (`item` once complete): the running turn takes it.
    pub(super) fn shown(&mut self, out: &mut Output, client: &str, item: Option<&str>) {
        let shown = &mut self.queued.shown;
        match shown.iter_mut().find(|(c, _)| c == client) {
            Some(seen) => seen.1 = item.map(str::to_owned).or(seen.1.take()),
            None => {
                if shown.len() == SHOWN {
                    shown.pop_front();
                }
                shown.push_back((client.to_owned(), item.map(str::to_owned)));
            }
        }
        self.adopt(out, client);
    }

    /// A turn Codex drained from its queue (or a steer that lost the race, or one it took as pending input) names
    /// `client`, a prompt of ours: the turn takes it.
    fn adopt(&mut self, out: &mut Output, client: &str) {
        let Some(turn) = self.turn.as_mut() else { return };
        if turn.prompts.iter().any(|(p, _)| p.0 == client) {
            return;
        }
        if let Some(at) = turn.steered.iter().position(|(p, _)| p.0 == client) {
            let (prompt, text) = turn.steered.remove(at);
            turn.prompts.push((prompt.clone(), text));
            return out.events.push(stage(prompt, PromptStage::Steered));
        }
        let row = match self.queued.rows.iter().position(|r| r.prompt.0 == client) {
            Some(at) => self.queued.rows.remove(at),
            None => match self.queued.steering.iter().position(|r| r.prompt.0 == client) {
                Some(at) => match self.queued.steering.remove(at) {
                    Some(row) => row,
                    None => return,
                },
                None => return,
            },
        };
        turn.prompts.push((row.prompt.clone(), row.text));
        out.events.push(stage(row.prompt, PromptStage::Started));
        out.events.push(ChatEvent::Run { run: RunState::Running });
    }

    /// A `thread/queue/list` page answered, the first right after the thread opened: a CLI with no queue says so; on a
    /// resumed thread, the rows naming a prompt the host handed back are gathered page by page and taken off once the
    /// last page is read, when a handed-back prompt no row names is sure never to run. A listing that fails for now
    /// settles nothing, so the host tells the next start the same prompts.
    pub(super) fn queue_listed(&mut self, out: &mut Output, outcome: Result<Value, RpcError>) {
        let result = match outcome {
            Ok(result) => result,
            // A CLI with no queue keeps no row to run.
            Err(err) if unsupported(&err) => {
                self.returned_left.clear();
                return self.no_queue(out);
            }
            Err(_) => return,
        };
        let Some(thread) = self.thread.clone().filter(|_| self.spec.resume) else { return };
        let rows = result.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
        for row in rows {
            let (Some(id), client) = (row.get("id").and_then(Value::as_str), row.get("clientUserMessageId").and_then(Value::as_str)) else {
                continue;
            };
            let Some(client) = client.filter(|c| self.spec.returned.iter().any(|p| p.0 == *c)) else { continue };
            self.queued.taking.push((PromptId(client.to_owned()), id.to_owned()));
        }
        match result.get("nextCursor").and_then(Value::as_str) {
            Some(cursor) => {
                self.request(out, "thread/queue/list", json!({"threadId": thread, "cursor": cursor}), Pending::QueueList);
            }
            // What the queue does not hold can never run; the rest is made sure of once its row is off.
            None => {
                let taking = std::mem::take(&mut self.queued.taking);
                self.returned_left.retain(|p| taking.iter().any(|(t, _)| t == p));
                for (prompt, submission) in taking {
                    self.unqueue(out, &thread, &submission, prompt, Unqueue::Drop);
                }
            }
        }
    }

    /// The host is ending the CLI: the rows this connection added come off the queue, so none runs after its prompt
    /// went back to the box.
    pub(super) fn closing(&mut self) -> Output {
        let mut out = Output::default();
        let Some(thread) = self.thread.clone() else { return out };
        let rows: Vec<Row> = std::mem::take(&mut self.queued.rows).into_iter().chain(self.queued.steering.drain(..)).collect();
        for row in rows {
            if let Some(submission) = &row.submission {
                self.unqueue(&mut out, &thread, submission, row.prompt.clone(), Unqueue::Drop);
            }
        }
        out
    }
}
