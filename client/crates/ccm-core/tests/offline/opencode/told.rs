//! What a chat was told, put together again from its events.

use std::collections::{BTreeMap, BTreeSet};

use ccm_domain::backend::chat::{Applied, BackgroundTask, ChatEvent, PromptId, PromptStage};

use super::rig::Rig;

/// Cards, tasks and settings as they stand.
pub type Seen = (BTreeSet<String>, Vec<BackgroundTask>, Option<Applied>);

impl Rig {
    /// The prompts ccm says were answered, with how their turns ended, and every turn's end in order. A command that
    /// starts no turn is over whenever it is.
    pub fn turns(&self) -> Vec<(Vec<PromptId>, bool, bool)> {
        let mut turns = Vec::new();
        let mut ended = None;
        for event in &self.events {
            match event {
                ChatEvent::TurnEnded { local: true, .. } => {}
                ChatEvent::TurnEnded { ok, interrupted, .. } => {
                    turns.extend(ended.replace((Vec::new(), *ok, *interrupted)));
                }
                ChatEvent::Run { .. } => turns.extend(ended.take()),
                ChatEvent::Prompt { prompt, stage: PromptStage::Completed } if !self.silent.contains(prompt) => {
                    if let Some((prompts, ..)) = &mut ended {
                        prompts.push(prompt.clone());
                    }
                }
                _ => {}
            }
        }
        turns.extend(ended);
        turns
    }

    pub fn tasks(&self) -> Vec<BackgroundTask> {
        let last =
            self.events.iter().rev().find_map(|e| if let ChatEvent::BackgroundTasks { tasks } = e { Some(tasks.clone()) } else { None });
        last.unwrap_or_default()
    }

    pub fn seen(&self) -> Seen {
        let settings =
            self.events.iter().rev().find_map(|e| if let ChatEvent::Settings(applied) = e { Some(applied.clone()) } else { None });
        (self.cards.keys().cloned().collect(), self.tasks(), settings)
    }

    /// Each block's whole text, by its message's place among the session's and its own there.
    pub fn blocks(&self) -> BTreeMap<(usize, u32), String> {
        let rows = &self.service.sessions[&self.root()].rows;
        let place = |id: &str| rows.iter().position(|r| r["id"] == id).unwrap_or_else(|| panic!("{id} has no row"));
        texts(&self.events).into_iter().map(|((id, index), text)| ((place(&id), index), text)).collect()
    }
}

fn texts(events: &[ChatEvent]) -> BTreeMap<(String, u32), String> {
    let mut blocks: BTreeMap<(String, u32), String> = BTreeMap::new();
    for event in events {
        match event {
            ChatEvent::BlockStart { message_id, index, .. } => {
                let new = blocks.insert((message_id.clone(), *index), String::new()).is_none();
                assert!(new, "block {index} of {message_id} started twice");
            }
            ChatEvent::Delta { message_id, index, text } => blocks.get_mut(&(message_id.clone(), *index)).unwrap().push_str(text),
            ChatEvent::ToolInput { message_id, index, input_json } => {
                input_json.clone_into(blocks.get_mut(&(message_id.clone(), *index)).unwrap());
            }
            _ => {}
        }
    }
    blocks
}
