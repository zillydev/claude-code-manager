//! A window's fold of one session's live stream: the blocks the CLI is writing and the prompts it took, each stamped
//! with the order it reached the window in, which is the order the append-only session file will hold them.

use crate::backend::chat::{BlockKind, ChatEvent, ChatSnapshot, HeldPrompt, ImageAttachment, PromptId, PromptStage};
use crate::backend::transcript::ToolResult;
use std::sync::Arc;

/// One content block of the live turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveBlock {
    pub message_id: String,
    /// The block's index in its API message: the file holds a message's n-th block as its n-th line.
    pub index: u32,
    pub kind: BlockKind,
    /// Text, thinking, or a tool call's input JSON so far.
    pub text: String,
    pub result: Option<Arc<ToolResult>>,
    pub tool_name: Option<String>,
    pub tool_id: Option<String>,
    pub model: Option<String>,
    /// The effort its message is answered at (Claude's).
    pub effort: Option<String>,
    /// Its `BlockStop` arrived.
    pub done: bool,
    /// The session file's uuid for it, once `Settled` named it.
    pub uuid: Option<String>,
    /// Its message's `StreamStart` said the file holds each block by its own uuid, in any order.
    pub settles_each: bool,
    /// Epoch ms when `BlockStart` arrived locally (`None` in snapshot/offline replays).
    pub at_ms: Option<i64>,
    pub(super) order: u64,
}

/// A prompt this window sent, while the transcript does not show it yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LivePrompt {
    pub prompt: PromptId,
    pub text: String,
    /// Shared, not owned: every fold of the session clones its prompts, and these are base64 pictures.
    pub images: Arc<[ImageAttachment]>,
    pub stage: PromptStage,
    /// Taken while a reply was streaming: the file holds it as its own line, never merged with its neighbours.
    pub mid_turn: bool,
    /// When the CLI took it (in stream order); an untaken prompt is a queue row, not part of the turn.
    pub(super) taken: Option<u64>,
    /// The turn it was taken in: only prompts of one turn's start share a file line.
    pub(super) turn: u64,
    /// The file's uuid for it when the file never holds the prompt's own id (Agy's user step), once `PromptSettled`
    /// named it.
    pub settled_as: Option<String>,
    /// The host has spoken of it (an event or a snapshot): until then a snapshot may predate it.
    heard: bool,
}

impl LivePrompt {
    /// Whether the CLI took it into a turn (it draws in the transcript, not the queue).
    pub fn is_taken(&self) -> bool {
        self.taken.is_some()
    }
}

/// A local slash command's printed output, drawn after the prompt that ran it until the file holds its line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveOutput {
    /// The output line's uuid; one without a line never reaches the file and leaves when its turn ends.
    pub uuid: Option<String>,
    pub text: String,
    pub(super) order: u64,
}

/// One window's live fold of one session: blocks and prompts in arrival order, until the transcript holds them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveTurn {
    pub(super) blocks: Vec<LiveBlock>,
    pub(super) prompts: Vec<LivePrompt>,
    pub(super) outputs: Vec<LiveOutput>,
    /// The streaming message's model, effort and `settles_each`, while a turn or Agy's detached stretch streams
    /// (`StreamStart` to `TurnEnded` or `Detached { active: false }`).
    streaming: Option<(Option<String>, Option<String>, bool)>,
    last_order: u64,
    /// Turns ended so far (`TurnEnded`, `Exit`): the number of the turn a prompt taken now belongs to.
    turn: u64,
}

impl LiveTurn {
    /// An empty fold: nothing streamed, nothing sent.
    pub fn new() -> LiveTurn {
        LiveTurn::default()
    }

    /// Rebuilds the fold from a host's snapshot: its prompts, then its stream replayed in order (a prompt the stream
    /// shows taken keeps its place among the blocks; one the stream predates goes ahead of them).
    pub fn from_snapshot(snapshot: &ChatSnapshot) -> LiveTurn {
        let mut live = LiveTurn::new();
        for held in &snapshot.prompts {
            let HeldPrompt { prompt, text, images, stage } = held.clone();
            let in_stream = snapshot.stream.iter().any(|e| matches!(e, ChatEvent::Prompt { prompt: p, .. } if *p == prompt));
            let taken = (!in_stream && is_in_turn(stage)).then(|| live.next_order());
            let images = images.into();
            live.prompts.push(LivePrompt { prompt, text, images, stage, mid_turn: false, taken, turn: 0, settled_as: None, heard: true });
        }
        for event in &snapshot.stream {
            live.apply(event);
        }
        live
    }

    /// Rebuilds the fold from a host's snapshot (`from_snapshot`), keeping the prompts sent here that the host had not
    /// spoken of when it took it: the host answers every send, so they follow the snapshot's own as it will report them.
    pub fn restore(&mut self, snapshot: &ChatSnapshot) {
        let listed = |p: &LivePrompt| snapshot.prompts.iter().any(|h| h.prompt == p.prompt);
        let unheard: Vec<LivePrompt> = self.prompts.iter().filter(|p| !p.heard && !listed(p)).cloned().collect();
        *self = LiveTurn::from_snapshot(snapshot);
        for p in unheard {
            self.sent(p.prompt, p.text, p.images, p.taken.is_none());
        }
    }

    /// This window sent `prompt` with `images`. `behind` is the queue's verdict that a turn runs or a prompt waits ahead:
    /// otherwise the CLI answers it next, so it is taken as it is sent and draws in the transcript at once.
    pub fn sent(&mut self, prompt: PromptId, text: String, images: impl Into<Arc<[ImageAttachment]>>, behind: bool) {
        if self.prompts.iter().any(|p| p.prompt == prompt) {
            return;
        }
        let taken = (!behind).then(|| self.next_order());
        let turn = self.turn;
        self.prompts.push(LivePrompt {
            prompt,
            text,
            images: images.into(),
            stage: PromptStage::Sending,
            mid_turn: false,
            taken,
            turn,
            settled_as: None,
            heard: false,
        });
    }

    /// Folds one host event; events about other concerns (requests, activity, settings) leave it unchanged.
    pub fn apply(&mut self, event: &ChatEvent) {
        self.apply_at(event, None);
    }

    /// Like [`Self::apply`], stamping `at_ms` onto a newly opened [`LiveBlock`] on `BlockStart`.
    pub fn apply_at(&mut self, event: &ChatEvent, at_ms: Option<i64>) {
        match event {
            ChatEvent::Prompt { prompt, stage } => self.prompt_stage(prompt, *stage),
            ChatEvent::StreamStart { model, effort, settles_each, .. } => {
                self.streaming = Some((model.clone(), effort.clone(), *settles_each))
            }
            ChatEvent::BlockStart { message_id, index, block, tool_name, tool_id } => {
                if self.block(message_id, *index).is_some() {
                    return;
                }
                let order = self.next_order();
                let (model, effort, settles_each) = self.streaming.clone().unwrap_or_default();
                self.blocks.push(LiveBlock {
                    message_id: message_id.clone(),
                    index: *index,
                    kind: *block,
                    text: String::new(),
                    tool_name: tool_name.clone(),
                    result: None,
                    tool_id: tool_id.clone(),
                    model,
                    effort,
                    done: false,
                    uuid: None,
                    settles_each,
                    at_ms,
                    order,
                });
            }
            ChatEvent::Delta { message_id, index, text } => {
                if let Some(b) = self.block(message_id, *index).filter(|b| !b.done) {
                    b.text.push_str(text);
                }
            }
            ChatEvent::ToolInput { message_id, index, input_json } => {
                if let Some(b) = self.block(message_id, *index).filter(|b| !b.done && b.kind == BlockKind::ToolUse) {
                    b.text.clone_from(input_json);
                }
            }
            ChatEvent::ToolOutputDelta { tool_id, text } => {
                if let Some(b) = self.blocks.iter_mut().rev().find(|b| b.tool_id.as_ref() == Some(tool_id)) {
                    let result = b.result.get_or_insert_with(|| Arc::new(ToolResult::text(tool_id, "", false)));
                    Arc::make_mut(result).text.push_str(text);
                }
            }
            ChatEvent::ToolOutput { result } => {
                if let Some(b) = self.blocks.iter_mut().rev().find(|b| b.tool_id.as_ref() == Some(&result.tool_id)) {
                    b.result = Some(Arc::new(result.clone()));
                }
            }
            ChatEvent::BlockStop { message_id, index } => {
                if let Some(b) = self.block(message_id, *index) {
                    b.done = true;
                }
            }
            ChatEvent::Settled { message_id, index, uuid } => {
                if let Some(b) = self.block(message_id, *index) {
                    b.uuid = Some(uuid.clone());
                }
            }
            ChatEvent::PromptSettled { prompt, uuid } => {
                if let Some(p) = self.prompts.iter_mut().find(|p| p.prompt == *prompt) {
                    p.settled_as = Some(uuid.clone());
                }
            }
            ChatEvent::CommandOutput { uuid, text } => {
                if uuid.is_some() && self.outputs.iter().any(|o| o.uuid == *uuid) {
                    return;
                }
                let order = self.next_order();
                self.outputs.push(LiveOutput { uuid: uuid.clone(), text: text.clone(), order });
            }
            // A block the CLI never settled (cut by a Stop, an error) never reaches the file, nor does an output with no line.
            ChatEvent::TurnEnded { .. } => {
                self.end_stream();
                self.turn += 1;
            }
            // Agy's work that outlived its turn ended: settled like a turn, though no prompt of it was taken.
            ChatEvent::Detached { active: false } => self.end_stream(),
            // Prompts the CLI never took go back to the composer (the queue machine's job); taken ones are in the file.
            ChatEvent::Exit { .. } => {
                self.end_stream();
                self.prompts.retain(|p| p.taken.is_some() && is_in_turn(p.stage));
                self.turn += 1;
            }
            _ => {}
        }
    }

    fn end_stream(&mut self) {
        self.blocks.retain(|b| b.uuid.is_some());
        self.outputs.retain(|o| o.uuid.is_some());
        self.streaming = None;
    }

    /// Whether the fold holds what only ended turns left (settled blocks and outputs, prompts taken by an earlier turn),
    /// all of which the session's file holds.
    pub fn has_ended(&self) -> bool {
        !self.is_streaming() && (!self.blocks.is_empty() || !self.outputs.is_empty() || self.prompts.iter().any(|p| self.ended(p)))
    }

    /// Lets go of what ended turns left, for a session no window draws: whoever shows it next reads them from its file.
    pub fn retire_ended(&mut self) {
        if self.is_streaming() {
            return;
        }
        self.blocks.clear();
        self.outputs.clear();
        let turn = self.turn;
        self.prompts.retain(|p| !ended_by(p, turn));
    }

    fn ended(&self, p: &LivePrompt) -> bool {
        ended_by(p, self.turn)
    }

    /// A prompt is taken into a turn that has not ended: the CLI answers it next, whether or not it has said it runs.
    pub fn turn_pending(&self) -> bool {
        self.prompts.iter().any(|p| p.taken.is_some() && !self.ended(p))
    }

    /// Whether a reply is streaming (between `StreamStart` and its end).
    pub fn is_streaming(&self) -> bool {
        self.streaming.is_some()
    }

    /// The live blocks in arrival order, handed-over ones excluded.
    pub fn blocks(&self) -> &[LiveBlock] {
        &self.blocks
    }

    /// The live command outputs in arrival order.
    pub fn outputs(&self) -> &[LiveOutput] {
        &self.outputs
    }

    /// This window's prompts the transcript does not hold yet, taken or waiting, in send order.
    pub fn prompts(&self) -> &[LivePrompt] {
        &self.prompts
    }

    fn prompt_stage(&mut self, prompt: &PromptId, stage: PromptStage) {
        let streaming = self.streaming.is_some();
        let Some(at) = self.prompts.iter().position(|p| p.prompt == *prompt) else { return };
        self.prompts[at].heard = true;
        match stage {
            PromptStage::Cancelled => {
                self.prompts.remove(at);
                return;
            }
            // A steer is the turn's for good: a late `Queued` or `Steering` never puts it back in the queue.
            PromptStage::Queued | PromptStage::Steering if self.prompts[at].stage == PromptStage::Steered => return,
            PromptStage::Started | PromptStage::Steered if self.prompts[at].taken.is_none() => {
                let (order, turn) = (self.next_order(), self.turn);
                let p = &mut self.prompts[at];
                (p.taken, p.turn) = (Some(order), turn);
                p.mid_turn = streaming || stage == PromptStage::Steered;
            }
            // Put back behind the turn (a Stop requeued it), or sent as the next turn's start while an earlier prompt of
            // that turn was already taken: it waits behind, a queue row again.
            PromptStage::Queued | PromptStage::Steering if self.prompts[at].stage == PromptStage::Started || self.taken_behind(at) => {
                let p = &mut self.prompts[at];
                p.taken = None;
                p.mid_turn = false;
            }
            _ => {}
        }
        self.prompts[at].stage = stage;
    }

    /// Whether `prompts[at]`, never started, was taken as it was sent with an earlier prompt of the same turn taken.
    fn taken_behind(&self, at: usize) -> bool {
        let p = &self.prompts[at];
        let Some(order) = p.taken.filter(|_| p.stage == PromptStage::Sending) else { return false };
        self.prompts.iter().any(|q| q.prompt != p.prompt && q.turn == p.turn && q.taken.is_some_and(|o| o < order))
    }

    fn block(&mut self, message_id: &str, index: u32) -> Option<&mut LiveBlock> {
        self.blocks.iter_mut().find(|b| b.message_id == message_id && b.index == index)
    }

    fn next_order(&mut self) -> u64 {
        self.last_order += 1;
        self.last_order
    }
}

/// Whether `p` was taken by a turn before `turn`, which has ended.
fn ended_by(p: &LivePrompt, turn: u64) -> bool {
    p.taken.is_some() && p.turn < turn
}

/// A stage at which the CLI has taken the prompt into a turn.
fn is_in_turn(stage: PromptStage) -> bool {
    matches!(stage, PromptStage::Started | PromptStage::Steered | PromptStage::Completed)
}
