//! The scripted Claude: what it streams to the window and what it writes to the session file, in Claude's order.

mod check;

use std::collections::{BTreeMap, BTreeSet};

use crate::backend::chat::{BlockKind, ChatEvent, HostExit, PromptId, PromptStage};
use crate::machines::host::LiveTurn;

pub(in crate::machines::host::tests) use check::render;

/// One step of a script; a step that makes no sense in the current state does nothing.
#[derive(Clone, Debug)]
pub(super) enum Op {
    /// The user sends a prompt: taken at once when idle with nothing waiting, else queued.
    Send,
    /// Withdraw the n-th queued prompt.
    Withdraw(usize),
    /// Idle with prompts waiting: Claude takes them all as one turn (one merged line).
    StartTurn,
    /// Open a block of kind 0 text, 1 thinking, 2 tool use (in the current message, or a new one).
    BlockStart(u8),
    Delta,
    /// Claude writes the open block's line before the window hears its stop.
    Line,
    /// The open block stops and settles (its line written now if `Line` did not).
    Stop,
    /// The next block starts a new API message.
    NewMessage,
    /// Between messages of a streaming turn, Claude takes every waiting prompt (one `queued_command` line each).
    TakeMidTurn,
    /// Stop: an open block without a line is cut; one with a line still settles.
    Interrupt,
    EndTurn,
    /// The CLI exits; prompts it never took go back to the composer.
    Exit,
    /// The transcript shows up to n more lines of the file.
    Settle(usize),
    HandOver,
}

/// A line of the session file.
#[derive(Clone, Debug)]
pub(in crate::machines::host::tests) enum Line {
    Prompt { uuid: String, merged: Vec<String>, text: String },
    Queued { uuid: String, source: String, text: String },
    Block { uuid: String, message_id: String, kind: BlockKind, text: String },
}

/// The block streaming now.
#[derive(Clone, Debug)]
struct Open {
    message_id: String,
    index: u32,
    kind: BlockKind,
    written: bool,
}

#[derive(Default)]
pub(super) struct Sim {
    pub(super) live: LiveTurn,
    pub(super) file: Vec<Line>,
    /// How many file lines the transcript shows.
    pub(super) shown: usize,
    running: bool,
    /// A message streamed in this turn (Claude's mid-turn state).
    streamed: bool,
    pub(super) queued: Vec<(PromptId, String)>,
    message: Option<(String, u32)>,
    open: Option<Open>,
    next_id: u32,
    /// Every block's text so far, by `(message_id, index)`; cut blocks leave when their turn ends.
    pub(super) blocks: BTreeMap<(String, u32), String>,
    /// Blocks streaming now that have no line (cut if the turn stops).
    unsettled: BTreeSet<(String, u32)>,
    /// Prompts Claude took, which the view must draw exactly once, each with the prompts its file line holds.
    pub(super) taken: BTreeMap<String, BTreeSet<String>>,
}

impl Sim {
    fn id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}{}", self.next_id)
    }

    fn emit(&mut self, event: ChatEvent) {
        self.live.apply(&event);
    }

    fn stage(&mut self, prompt: &PromptId, stage: PromptStage) {
        self.emit(ChatEvent::Prompt { prompt: prompt.clone(), stage });
    }

    /// Claude takes `prompts` as one file line, then reports each started.
    fn take(&mut self, prompts: &[PromptId]) {
        let line: BTreeSet<String> = prompts.iter().map(|p| p.0.clone()).collect();
        for prompt in prompts {
            self.taken.insert(prompt.0.clone(), line.clone());
            self.stage(prompt, PromptStage::Started);
        }
    }

    pub(super) fn step(&mut self, op: Op) {
        match op {
            Op::Send => {
                let prompt = PromptId(self.id("p"));
                let text = format!("text of {}", prompt.0);
                let behind = self.running || !self.queued.is_empty();
                self.live.sent(prompt.clone(), text.clone(), Vec::new(), behind);
                self.stage(&prompt, PromptStage::Queued);
                if behind {
                    self.queued.push((prompt, text));
                } else {
                    self.file.push(Line::Prompt { uuid: prompt.0.clone(), merged: Vec::new(), text });
                    self.take(&[prompt]);
                    self.running = true;
                }
            }
            Op::Withdraw(n) if !self.queued.is_empty() => {
                let (prompt, _) = self.queued.remove(n % self.queued.len());
                self.stage(&prompt, PromptStage::Cancelled);
            }
            Op::StartTurn if !self.running && !self.queued.is_empty() => {
                let taken = std::mem::take(&mut self.queued);
                let uuids: Vec<String> = taken.iter().map(|(p, _)| p.0.clone()).collect();
                let text = taken.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n");
                let merged = uuids[..uuids.len() - 1].to_vec();
                self.file.push(Line::Prompt { uuid: uuids[uuids.len() - 1].clone(), merged, text });
                self.take(&taken.into_iter().map(|(p, _)| p).collect::<Vec<_>>());
                self.running = true;
            }
            Op::BlockStart(kind) if self.running && self.open.is_none() => self.block_start(kind),
            Op::Delta => {
                let Some(open) = self.open.clone().filter(|o| !o.written) else { return };
                let text = format!("{} ", self.id("d"));
                self.blocks.entry((open.message_id.clone(), open.index)).or_default().push_str(&text);
                self.emit(ChatEvent::Delta { message_id: open.message_id, index: open.index, text });
            }
            Op::Line => self.write_line(),
            Op::Stop => self.stop(),
            Op::NewMessage if self.open.is_none() => self.message = None,
            Op::TakeMidTurn if self.running && self.streamed && self.open.is_none() => {
                for (prompt, text) in std::mem::take(&mut self.queued) {
                    let uuid = self.id("q");
                    self.file.push(Line::Queued { uuid, source: prompt.0.clone(), text });
                    self.take(&[prompt]);
                }
            }
            Op::Interrupt if self.running => {
                if self.open.as_ref().is_some_and(|o| o.written) {
                    self.stop();
                }
                self.open = None;
                self.end(ChatEvent::TurnEnded { ok: false, interrupted: true, local: false, text: None });
            }
            Op::EndTurn if self.running && self.open.is_none() => {
                self.end(ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
            }
            Op::Exit => {
                // The driver settles a block whose line Claude already wrote before it reports the exit.
                if self.open.as_ref().is_some_and(|o| o.written) {
                    self.stop();
                }
                self.open = None;
                let exit = HostExit {
                    code: Some(1),
                    stderr_tail: Vec::new(),
                    closed: false,
                    at_start: false,
                    during_turn: self.running,
                    spawn_failed: false,
                };
                self.end(ChatEvent::Exit { exit });
                self.queued.clear();
            }
            Op::Settle(n) => self.shown = (self.shown + n).min(self.file.len()),
            Op::HandOver => {
                let turns = render(&self.file[..self.shown]);
                let before = format!("{:?}", self.live.view(&turns));
                let mut live = self.live.clone();
                live.hand_over(&turns);
                assert_eq!(format!("{:?}", live.view(&turns)), before, "handing over never changes the view");
                self.live = live;
            }
            _ => {}
        }
    }

    fn block_start(&mut self, kind: u8) {
        let (message_id, index) = match self.message.take() {
            Some((id, next)) => (id, next),
            None => {
                let id = self.id("m");
                self.emit(ChatEvent::StreamStart {
                    message_id: id.clone(),
                    model: Some("opus".into()),
                    effort: None,
                    prompts: Vec::new(),
                    settles_each: false,
                });
                self.streamed = true;
                (id, 0)
            }
        };
        let kind = [BlockKind::Text, BlockKind::Thinking, BlockKind::ToolUse][usize::from(kind) % 3];
        let tool = (kind == BlockKind::ToolUse).then(|| format!("tool{index}"));
        self.emit(ChatEvent::BlockStart { message_id: message_id.clone(), index, block: kind, tool_name: tool.clone(), tool_id: tool });
        self.blocks.insert((message_id.clone(), index), String::new());
        self.unsettled.insert((message_id.clone(), index));
        self.message = Some((message_id.clone(), index + 1));
        self.open = Some(Open { message_id, index, kind, written: false });
    }

    fn write_line(&mut self) {
        let Some(open) = self.open.as_mut().filter(|o| !o.written) else { return };
        open.written = true;
        let key = (open.message_id.clone(), open.index);
        let text = self.blocks.get(&key).cloned().unwrap_or_default();
        let (message_id, kind) = (open.message_id.clone(), open.kind);
        self.unsettled.remove(&key);
        let uuid = format!("line-{}-{}", key.0, key.1);
        self.file.push(Line::Block { uuid, message_id, kind, text });
    }

    fn stop(&mut self) {
        self.write_line();
        let Some(open) = self.open.take() else { return };
        self.emit(ChatEvent::BlockStop { message_id: open.message_id.clone(), index: open.index });
        let uuid = format!("line-{}-{}", open.message_id, open.index);
        self.emit(ChatEvent::Settled { message_id: open.message_id, index: open.index, uuid });
    }

    fn end(&mut self, event: ChatEvent) {
        self.emit(event);
        for key in std::mem::take(&mut self.unsettled) {
            self.blocks.remove(&key);
        }
        (self.running, self.streamed, self.message) = (false, false, None);
    }

    /// Ends the script cleanly: the open block stops, the turn ends, every waiting prompt runs, the file shows all.
    pub(super) fn finish(&mut self) {
        self.stop();
        self.step(Op::EndTurn);
        if !self.queued.is_empty() {
            self.step(Op::StartTurn);
            self.step(Op::EndTurn);
        }
        self.shown = self.file.len();
    }
}
