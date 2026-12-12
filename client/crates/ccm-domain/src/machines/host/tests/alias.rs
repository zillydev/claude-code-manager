//! A scripted Agy: its prompts never appear in the file under their own ids, only as user steps, and its steps name no
//! API message. Before the turn's end (or the CLI's exit) reaches the window, the host reads the turn's steps and names
//! each prompt's step (`PromptSettled`) and settles every live block on the turn's last step. The tail shows whole
//! settled turns. Each taken prompt and streamed block draws exactly once, and nothing jumps.

use std::collections::BTreeMap;

use proptest::prelude::*;

use super::script::{Line, render};
use crate::backend::chat::{BlockKind, ChatEvent, HostExit, PromptId, PromptStage};
use crate::backend::transcript::TurnKind;
use crate::machines::host::{LiveTurn, ViewItem};

#[derive(Clone, Debug)]
enum Op {
    /// Idle: starts a turn. Mid-turn: a steer, its own step.
    Send,
    Block,
    EndTurn,
    Exit,
    Settle(usize),
    HandOver,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Prompt(String),
    Block(String, u32),
}

#[derive(Default)]
struct Agy {
    live: LiveTurn,
    file: Vec<Line>,
    shown: usize,
    /// The file's length after each settled turn: where the tail may stop.
    settled: Vec<usize>,
    /// The running turn's prompts and their steps.
    turn: Vec<(PromptId, String)>,
    message: Option<(String, u32)>,
    next: u32,
    step_of: BTreeMap<String, String>,
    /// Every streamed block, by its file line's uuid.
    blocks: BTreeMap<String, (String, u32)>,
    /// The running turn's blocks.
    open: Vec<(String, u32)>,
}

impl Agy {
    fn id(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }

    fn step(&mut self, op: Op) {
        match op {
            Op::Send => {
                let (prompt, step) = (PromptId(self.id("p")), self.id("step"));
                let steer = !self.turn.is_empty();
                self.live.sent(prompt.clone(), prompt.0.clone(), Vec::new(), steer);
                let stage = if steer { PromptStage::Steered } else { PromptStage::Started };
                self.live.apply(&ChatEvent::Prompt { prompt: prompt.clone(), stage });
                self.file.push(Line::Prompt { uuid: step.clone(), merged: Vec::new(), text: prompt.0.clone() });
                self.step_of.insert(step.clone(), prompt.0.clone());
                self.turn.push((prompt, step));
            }
            Op::Block if !self.turn.is_empty() => {
                let (message_id, index) = match self.message.take() {
                    Some(m) => m,
                    None => {
                        let id = self.id("m");
                        self.live.apply(&ChatEvent::StreamStart {
                            message_id: id.clone(),
                            model: None,
                            effort: None,
                            prompts: Vec::new(),
                            settles_each: false,
                        });
                        (id, 0)
                    }
                };
                let (m, text) = (message_id.clone(), format!("block {message_id}/{index}"));
                self.live.apply(&ChatEvent::BlockStart {
                    message_id: m.clone(),
                    index,
                    block: BlockKind::Text,
                    tool_name: None,
                    tool_id: None,
                });
                self.live.apply(&ChatEvent::Delta { message_id: m.clone(), index, text: text.clone() });
                self.live.apply(&ChatEvent::BlockStop { message_id: m.clone(), index });
                let uuid = self.id("line");
                self.file.push(Line::Block { uuid: uuid.clone(), message_id: m.clone(), kind: BlockKind::Text, text });
                self.blocks.insert(uuid, (m.clone(), index));
                self.open.push((m, index));
                self.message = Some((message_id, index + 1));
            }
            Op::EndTurn if !self.turn.is_empty() => {
                self.settle();
                self.live.apply(&ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
            }
            Op::Exit => {
                self.settle();
                let exit = HostExit {
                    code: Some(1),
                    stderr_tail: Vec::new(),
                    closed: false,
                    at_start: false,
                    during_turn: true,
                    spawn_failed: false,
                };
                self.live.apply(&ChatEvent::Exit { exit });
            }
            Op::Settle(n) => {
                let next = self.settled.iter().filter(|at| **at > self.shown).nth(n.saturating_sub(1).min(self.settled.len()));
                self.shown = next.or(self.settled.last()).copied().unwrap_or(0).max(self.shown);
            }
            Op::HandOver => {
                let turns = self.turns();
                let before = format!("{:?}", self.live.view(&turns));
                self.live.hand_over(&turns);
                assert_eq!(format!("{:?}", self.live.view(&turns)), before, "handing over never changes the view");
            }
            _ => {}
        }
    }

    /// The host read the turn's steps: every prompt is named by its step, every block settles on the turn's last line,
    /// and the tail may show the turn.
    fn settle(&mut self) {
        let last = self.file.iter().rev().find_map(|l| if let Line::Block { uuid, .. } = l { Some(uuid.clone()) } else { None });
        for (message_id, index) in std::mem::take(&mut self.open) {
            let uuid = last.clone().unwrap_or_else(|| panic!("a block with no line"));
            self.live.apply(&ChatEvent::Settled { message_id, index, uuid });
        }
        for (prompt, uuid) in std::mem::take(&mut self.turn) {
            self.live.apply(&ChatEvent::PromptSettled { prompt, uuid });
        }
        self.message = None;
        self.settled.push(self.file.len());
    }

    /// The shown lines as Agy's store renders them: assistant turns name no API message.
    fn turns(&self) -> Vec<crate::backend::transcript::Turn> {
        let mut turns = render(&self.file[..self.shown]);
        for t in &mut turns {
            t.message_ids.clear();
        }
        turns
    }

    fn keys(&self) -> Vec<Key> {
        let turns = self.turns();
        let mut out = Vec::new();
        for item in self.live.view(&turns) {
            match item {
                ViewItem::Turn(t) => match &t.kind {
                    TurnKind::Assistant { .. } => {
                        out.extend(t.uuids.iter().filter_map(|u| self.blocks.get(u)).map(|(m, i)| Key::Block(m.clone(), *i)));
                    }
                    _ => out.push(Key::Prompt(self.step_of.get(&t.uuid).cloned().unwrap_or_else(|| panic!("no step {}", t.uuid)))),
                },
                ViewItem::Reply { blocks, .. } => out.extend(blocks.iter().map(|b| Key::Block(b.message_id.clone(), b.index))),
                ViewItem::Prompt(p) => out.extend(p.prompts.iter().map(|q| Key::Prompt(q.prompt.0.clone()))),
                ViewItem::Output(o) => panic!("no command ran, yet {o:?} draws"),
            }
        }
        out
    }

    fn check(&self, before: &[Key]) -> Vec<Key> {
        let now = self.keys();
        let mut sorted = now.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), now.len(), "an item drew twice: {now:?}");
        let mut want: Vec<Key> = self.step_of.values().map(|p| Key::Prompt(p.clone())).collect();
        want.extend(self.blocks.values().map(|(m, i)| Key::Block(m.clone(), *i)));
        want.sort();
        assert_eq!(sorted, want, "every taken prompt and streamed block draws");
        let kept: Vec<&Key> = before.iter().filter(|k| now.contains(k)).collect();
        let kept_now: Vec<&Key> = now.iter().filter(|k| before.contains(k)).collect();
        assert_eq!(kept, kept_now, "an item moved");
        now
    }
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => Just(Op::Send),
        4 => Just(Op::Block),
        2 => Just(Op::EndTurn),
        1 => Just(Op::Exit),
        3 => (1usize..4).prop_map(Op::Settle),
        1 => Just(Op::HandOver),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn an_agy_prompt_draws_once_live_or_as_its_settled_step(ops in prop::collection::vec(op(), 0..60)) {
        let mut agy = Agy::default();
        let mut keys = agy.check(&[]);
        for op in ops {
            agy.step(op);
            keys = agy.check(&keys);
        }
        agy.step(Op::EndTurn);
        agy.step(Op::Settle(usize::MAX));
        agy.check(&keys);
        let turns = agy.turns();
        prop_assert_eq!(agy.shown, agy.file.len());
        prop_assert_eq!(agy.live.view(&turns).len(), turns.len(), "after the full settle nothing draws live");
    }
}
