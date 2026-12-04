//! A fake driver's turns: the beats of a reply played as each provider's real driver reports them, from the prompt's
//! line to how the turn ends (played out, failed, local, stopped, crashed) and any detached work after it.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{Activity, BlockKind, ChatEvent, HostExit, PromptId, PromptStage, RunState, TurnFailure};
use ccm_domain::backend::request::RequestCard;
use ccm_domain::backend::transcript::TurnKind;

use super::player::{Player, Stop};
use crate::fake::hooks::{ASK, CANCEL_REPLY, CUT, SETTLE, TURN_END};
use crate::fake::script::{Beat, Reply};
use crate::util::lock;

/// How a reply's beats ended.
enum End {
    Played,
    Failed(TurnFailure),
    /// A local slash command printed this.
    Local(String),
    Crashed,
}

impl Player {
    /// Runs `first` as a turn, then (Claude) every prompt that waited behind it, then what arrived meanwhile.
    pub(super) fn run_turns(&mut self, first: Vec<(PromptId, String)>) {
        if self.provider == Provider::Claude {
            first.iter().for_each(|(p, _)| self.stage(p, PromptStage::Queued));
        }
        let mut next = first;
        while !next.is_empty() && !self.emitter.is_gone() {
            self.turn(&next);
            next = std::mem::take(&mut self.queued);
        }
        self.drain_early();
    }

    fn turn(&mut self, prompts: &[(PromptId, String)]) {
        let text = prompts.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n");
        let reply = lock(&self.replies).pop_front();
        let reply = reply.unwrap_or_else(|| Reply::echo(&text));
        let (detached, beats): (Vec<&Beat>, Vec<&Beat>) = reply.beats.iter().partition(|b| matches!(b, Beat::Detached(_)));
        let local = matches!(beats.first(), Some(Beat::Command { .. }));
        self.begin(prompts, &text, local);
        let end = self.play(&beats);
        self.end(end, prompts, &text);
        for beat in detached {
            if let Beat::Detached(beats) = beat {
                self.detached(beats);
            }
        }
        self.set_running(false);
        (self.turn, self.message, self.open, self.stop) = (Vec::new(), None, None, None);
    }

    fn begin(&mut self, prompts: &[(PromptId, String)], text: &str, local: bool) {
        self.set_running(true);
        (self.turn, self.blocks, self.streamed, self.stop) = (prompts.iter().map(|(p, _)| p.clone()).collect(), 0, false, None);
        self.text.clear();
        if !local {
            match self.provider {
                // One line for the prompts taken together: the last one's uuid, the earlier merged into it.
                Provider::Claude => {
                    let (uuid, merged) = self.line_of(prompts);
                    self.write(uuid, TurnKind::User { text: text.to_owned(), images: Vec::new() }, |t| t.merged_uuids = merged);
                }
                Provider::Agy => {
                    for (_, text) in prompts {
                        self.user_step(text.clone());
                    }
                }
            }
        }
        for (prompt, _) in prompts {
            self.stage(prompt, PromptStage::Started);
        }
        self.emit(ChatEvent::Run { run: RunState::Running });
        self.activity(Some("requesting"));
    }

    fn play(&mut self, beats: &[&Beat]) -> End {
        for beat in beats {
            if self.halted() {
                break;
            }
            match beat {
                Beat::Thinking(deltas) => {
                    self.block(BlockKind::Thinking, deltas, None);
                }
                Beat::Text(deltas) => {
                    self.block(BlockKind::Text, deltas, None);
                }
                Beat::Tool { name, input_json, output, is_error } => self.tool(name, input_json, output, *is_error),
                Beat::NewMessage => self.message = None,
                Beat::TakeQueued => self.take_queued(),
                Beat::Ask(card) => self.ask(card),
                Beat::Point(name) => {
                    self.point(name);
                }
                Beat::Fail(failure) => return End::Failed(failure.clone()),
                Beat::Crash { code, stderr_tail } => {
                    let exit =
                        HostExit { code: *code, stderr_tail: stderr_tail.clone(), closed: false, at_start: false, during_turn: true };
                    self.emit(ChatEvent::Exit { exit });
                    return End::Crashed;
                }
                Beat::Command { output } => return End::Local(output.clone()),
                Beat::Detached(_) => {}
                Beat::Retry { attempt, max, delay_ms, cause } => {
                    let now = self.now();
                    let (retry, retry_cause, retry_at_ms) = (Some((*attempt, *max)), Some(cause.clone()), Some(now + delay_ms));
                    let label = Some("retrying".to_owned());
                    let activity = Activity { label, since_ms: Some(now), retry, retry_cause, retry_at_ms, ..Activity::default() };
                    self.emit(ChatEvent::Activity { activity });
                }
                Beat::Tokens(tokens) => {
                    let (label, since_ms) = (Some("thinking".to_owned()), Some(self.now()));
                    self.emit(ChatEvent::Activity { activity: Activity { label, since_ms, tokens: Some(*tokens), ..Activity::default() } });
                }
            }
        }
        End::Played
    }

    fn end(&mut self, end: End, prompts: &[(PromptId, String)], text: &str) {
        if matches!(end, End::Played) {
            self.point(TURN_END);
        }
        if self.emitter.is_gone() || self.stop == Some(Stop::Gone) {
            return;
        }
        if self.stop.take().is_some() {
            return self.cut();
        }
        match end {
            End::Played => {
                self.flush_steers();
                let text = (!self.text.is_empty()).then(|| self.text.clone());
                self.finish(ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text }, PromptStage::Completed);
            }
            End::Failed(mut failure) => {
                failure.prompts = self.turn.clone();
                self.flush_steers();
                let error = self.line();
                self.write(error, TurnKind::ApiError { text: failure.message.clone() }, |_| ());
                self.emit(ChatEvent::Failure { failure });
                self.finish(ChatEvent::TurnEnded { ok: false, interrupted: false, local: false, text: None }, PromptStage::Completed);
            }
            End::Local(output) => {
                // The output is printed before its line is written, which a test may hold apart (`SETTLE`): the
                // window draws it live, then hands it over to the file's command row.
                let ((uuid, merged), out) = (self.line_of(prompts), self.line());
                self.emit(ChatEvent::CommandOutput { uuid: Some(out.clone()), text: output.clone() });
                self.point(SETTLE);
                if self.emitter.is_gone() || self.stop == Some(Stop::Gone) {
                    return;
                }
                let kind = TurnKind::Command { command: text.to_owned(), output: Some(output) };
                self.write(uuid, kind, |t| {
                    t.uuids.push(out);
                    t.merged_uuids = merged;
                });
                self.finish(ChatEvent::TurnEnded { ok: true, interrupted: false, local: true, text: None }, PromptStage::Completed);
            }
            End::Crashed => {}
        }
    }

    /// The turn stopped (Interrupt, Send now): Claude cuts the open block and writes its interrupt line; Agy's turn ends
    /// only when its prompt RPC replies to `session/cancel`, and every prompt of it reads cancelled.
    fn cut(&mut self) {
        // An answer read from here on finds no card: it is refused, and settles the card in place of a cancel.
        let card = self.card.take();
        self.point(CUT);
        if self.emitter.is_gone() || self.stop == Some(Stop::Gone) {
            return;
        }
        self.card = card;
        if let Some(card) = self.close_card() {
            self.emit(ChatEvent::RequestCancelled { request: card });
        }
        match self.provider {
            Provider::Claude => {
                let line = self.line();
                self.write(line, TurnKind::Interrupted, |_| ());
                self.finish(ChatEvent::TurnEnded { ok: false, interrupted: true, local: false, text: None }, PromptStage::Completed);
            }
            Provider::Agy => {
                self.point(CANCEL_REPLY);
                if self.emitter.is_gone() || self.stop == Some(Stop::Gone) {
                    return;
                }
                if let Some((message_id, index)) = self.open.take() {
                    self.emit(ChatEvent::BlockStop { message_id, index });
                }
                self.flush_steers();
                let text = (!self.text.is_empty()).then(|| self.text.clone());
                self.finish(ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text }, PromptStage::Cancelled);
            }
        }
    }

    fn finish(&mut self, ended: ChatEvent, stage: PromptStage) {
        self.emit(ended);
        for prompt in self.turn.clone() {
            self.stage(&prompt, stage);
        }
        self.emit(ChatEvent::Run { run: RunState::Idle });
        self.activity(None);
    }

    /// Agy work after the turn settled, in a message of its own, ended by a `usage_update`.
    fn detached(&mut self, beats: &[Beat]) {
        if self.emitter.is_gone() {
            return;
        }
        self.set_running(false);
        (self.turn, self.message, self.streamed) = (Vec::new(), None, false);
        self.emit(ChatEvent::Detached { active: true });
        self.activity(Some("background"));
        let beats: Vec<&Beat> = beats.iter().collect();
        if matches!(self.play(&beats), End::Crashed) || self.emitter.is_gone() || self.stop.take() == Some(Stop::Gone) {
            return;
        }
        if let Some(card) = self.close_card() {
            self.emit(ChatEvent::RequestCancelled { request: card });
        }
        if let Some((message_id, index)) = self.open.take() {
            self.emit(ChatEvent::BlockStop { message_id, index });
        }
        self.emit(ChatEvent::Detached { active: false });
        self.activity(None);
    }

    fn ask(&mut self, card: &RequestCard) {
        self.open_card(card);
        self.emit(ChatEvent::Request { card: card.clone() });
        self.emit(ChatEvent::Run { run: RunState::RequiresAction });
        self.wait_card(ASK);
    }
}
