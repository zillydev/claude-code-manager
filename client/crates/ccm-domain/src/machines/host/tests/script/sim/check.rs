//! What the scripted file renders to, and the reconciliation invariants over `LiveTurn::view`.

use std::collections::{BTreeMap, BTreeSet};

use super::{Line, Sim};
use crate::backend::chat::BlockKind;
use crate::backend::transcript::{Block, Turn, TurnKind};
use crate::machines::host::ViewItem;

/// The settled transcript of `lines`, as discovery renders a Claude file: a prompt line (merged sends included) or a
/// `queued_command` is a user turn, and consecutive block lines are one assistant turn.
pub(in crate::machines::host::tests) fn render(lines: &[Line]) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    for line in lines {
        let user = |uuid: &str, text: &str| Turn {
            uuid: uuid.to_string(),
            uuids: vec![uuid.to_string()],
            sent_as: None,
            merged_uuids: Vec::new(),
            message_ids: Vec::new(),
            fork_uuid: None,
            at_ms: None,
            kind: TurnKind::User { text: text.to_string(), images: Vec::new() },
        };
        match line {
            Line::Prompt { uuid, merged, text } => turns.push(Turn { merged_uuids: merged.clone(), ..user(uuid, text) }),
            Line::Queued { uuid, source, text } => turns.push(Turn { sent_as: Some(source.clone()), ..user(uuid, text) }),
            Line::Block { uuid, message_id, kind, text } => {
                let block = match kind {
                    BlockKind::Text => Block::Text { text: text.clone() },
                    BlockKind::Thinking => Block::thinking(text.clone()),
                    BlockKind::ToolUse => Block::ToolCall {
                        id: String::new(),
                        name: String::new(),
                        input_json: text.clone(),
                        summary: String::new(),
                        result: None,
                        context_tokens: None,
                    },
                };
                if let Some(Turn { uuids, message_ids, kind: TurnKind::Assistant { blocks, .. }, .. }) = turns.last_mut() {
                    uuids.push(uuid.clone());
                    message_ids.push(message_id.clone());
                    blocks.push(block);
                    continue;
                }
                turns.push(Turn {
                    uuid: uuid.clone(),
                    uuids: vec![uuid.clone()],
                    sent_as: None,
                    merged_uuids: Vec::new(),
                    message_ids: vec![message_id.clone()],
                    fork_uuid: None,
                    at_ms: None,
                    kind: TurnKind::Assistant {
                        model: None,
                        effort: None,
                        fast: None,
                        context_tokens: None,
                        block_times: Vec::new(),
                        blocks: vec![block],
                    },
                });
            }
        }
    }
    turns
}

/// What one drawn item stands for: a block by its message and index, a prompt by its id.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::machines::host::tests) enum Key {
    Block(String, u32),
    Prompt(String),
}

fn block_text(block: &Block) -> &str {
    match block {
        Block::Text { text } | Block::Thinking { text, .. } | Block::Narration { text } => text,
        Block::ToolCall { input_json, .. } => input_json,
    }
}

/// The view flattened to keys in draw order, each block with the text it draws.
pub(in crate::machines::host::tests) fn keys(view: &[ViewItem<'_>]) -> Vec<(Key, Option<String>)> {
    let mut out = Vec::new();
    let mut lines: BTreeMap<&str, u32> = BTreeMap::new();
    for item in view {
        match item {
            ViewItem::Turn(turn) => match &turn.kind {
                TurnKind::Assistant { blocks, .. } => {
                    for (id, block) in turn.message_ids.iter().zip(blocks) {
                        let rank = lines.entry(id.as_str()).or_insert(0);
                        out.push((Key::Block(id.clone(), *rank), Some(block_text(block).to_string())));
                        *rank += 1;
                    }
                }
                _ => match &turn.sent_as {
                    Some(source) => out.push((Key::Prompt(source.clone()), None)),
                    None => {
                        out.extend(turn.merged_uuids.iter().map(|u| (Key::Prompt(u.clone()), None)));
                        out.push((Key::Prompt(turn.uuid.clone()), None));
                    }
                },
            },
            ViewItem::Reply { blocks, .. } => {
                out.extend(blocks.iter().map(|b| (Key::Block(b.message_id.clone(), b.index), Some(b.text.clone()))));
            }
            ViewItem::Prompt(item) => out.extend(item.prompts.iter().map(|p| (Key::Prompt(p.prompt.0.clone()), None))),
            ViewItem::Output(o) => panic!("the script runs no command, yet {o:?} draws"),
        }
    }
    out
}

impl Sim {
    /// Checks the view against what was streamed and written, and returns its keys in draw order.
    pub(in crate::machines::host::tests) fn check(&self) -> Vec<Key> {
        let turns = render(&self.file[..self.shown]);
        let view = self.live.view(&turns);
        let drawn = keys(&view);
        let mut seen: BTreeMap<&Key, usize> = BTreeMap::new();
        for (key, text) in &drawn {
            *seen.entry(key).or_insert(0) += 1;
            if let (Key::Block(id, index), Some(text)) = (key, text) {
                let streamed = self.blocks.get(&(id.clone(), *index));
                assert_eq!(streamed, Some(text), "block {id}/{index} draws the text it streamed");
            }
        }
        assert!(seen.values().all(|n| *n == 1), "an item drew twice: {drawn:?}");
        for (id, index) in self.blocks.keys() {
            assert!(seen.contains_key(&Key::Block(id.clone(), *index)), "streamed block {id}/{index} is missing: {drawn:?}");
        }
        for prompt in self.taken.keys() {
            assert!(seen.contains_key(&Key::Prompt(prompt.clone())), "taken prompt {prompt} is missing: {drawn:?}");
        }
        for item in &view {
            let ViewItem::Prompt(item) = item else { continue };
            let ids: BTreeSet<String> = item.prompts.iter().map(|p| p.prompt.0.clone()).collect();
            for id in &ids {
                assert_eq!(self.taken.get(id), Some(&ids), "a live prompt item is exactly the file line that will hold it");
            }
        }
        let rows: Vec<&str> = self.live.prompts().iter().filter(|p| !p.is_taken()).map(|p| p.prompt.0.as_str()).collect();
        let queued: Vec<&str> = self.queued.iter().map(|(p, _)| p.0.as_str()).collect();
        assert_eq!(rows, queued, "untaken prompts are exactly the waiting ones");
        let blocks = drawn.iter().filter(|(k, _)| matches!(k, Key::Block(..))).count();
        let prompts = drawn.len() - blocks;
        assert_eq!((blocks, prompts), (self.blocks.len(), self.taken.len()), "only streamed blocks and taken prompts draw");
        drawn.into_iter().map(|(key, _)| key).collect()
    }

    /// `check`, plus zero jump: the items drawn both before and now keep their relative order.
    pub(in crate::machines::host::tests) fn check_against(&self, before: &[Key]) -> Vec<Key> {
        let now = self.check();
        let (was, is): (BTreeSet<&Key>, BTreeSet<&Key>) = (before.iter().collect(), now.iter().collect());
        let kept_before: Vec<&Key> = before.iter().filter(|k| is.contains(k)).collect();
        let kept_now: Vec<&Key> = now.iter().filter(|k| was.contains(k)).collect();
        assert_eq!(kept_before, kept_now, "an item moved");
        now
    }
}
