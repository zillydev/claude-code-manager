//! A fake driver's blocks and file lines: each block streamed as its provider's driver reports it, and the lines the
//! session file gets in the order the CLI writes them (a block's line before its `Settled`, a result before `ToolDone`).

use ccm_domain::Provider;
use ccm_domain::backend::chat::{BlockKind, ChatEvent, PromptId, PromptStage};
use ccm_domain::backend::transcript::{Block, ToolResult, Turn, TurnKind};

use super::player::Player;
use crate::fake::hooks::{SETTLE, STREAM};

/// A tool call as its block carries it.
pub(super) struct Call<'a> {
    pub(super) name: &'a str,
    pub(super) id: &'a str,
    pub(super) input_json: &'a str,
}

impl Player {
    /// Streams one block; its settled uuid once its line is written, `None` when the turn stopped first.
    pub(super) fn block(&mut self, kind: BlockKind, deltas: &[String], call: Option<Call<'_>>) -> Option<String> {
        self.flush_steers();
        let (message_id, index) = self.next_index();
        let k = self.blocks;
        self.blocks += 1;
        let (tool_name, tool_id) = (call.as_ref().map(|c| c.name.to_owned()), call.as_ref().map(|c| c.id.to_owned()));
        self.emit(ChatEvent::BlockStart { message_id: message_id.clone(), index, block: kind, tool_name, tool_id });
        let label = match (&call, kind) {
            (Some(call), _) => format!("tool:{}", call.name),
            (None, BlockKind::Thinking) => "thinking".to_owned(),
            (None, _) => "responding".to_owned(),
        };
        self.activity(Some(&label));
        self.open = Some((message_id.clone(), index));
        let middle = deltas.len().saturating_sub(1) / 2;
        let mut body = String::new();
        for (i, text) in deltas.iter().enumerate() {
            self.emit(ChatEvent::Delta { message_id: message_id.clone(), index, text: text.clone() });
            body.push_str(text);
            if i == middle && !(self.point(STREAM) && self.point(&format!("{STREAM}-{k}"))) {
                return None;
            }
        }
        self.open = None;
        self.emit(ChatEvent::BlockStop { message_id: message_id.clone(), index });
        if !self.point(SETTLE) {
            return None;
        }
        if kind == BlockKind::Text {
            self.text.push_str(&body);
        }
        let uuid = self.write_block(&message_id, kind, body, call);
        self.emit(ChatEvent::Settled { message_id, index, uuid: uuid.clone() });
        Some(uuid)
    }

    pub(super) fn tool(&mut self, name: &str, input_json: &str, output: &str, is_error: bool) {
        let id = format!("toolu_fake_{:x}_{}", self.host, self.blocks);
        // Both CLIs report a call's input before its block stops: Claude in pieces, agy whole.
        let deltas = [input_json.to_owned()];
        if self.block(BlockKind::ToolUse, &deltas, Some(Call { name, id: &id, input_json })).is_none() {
            return;
        }
        let line = self.line();
        let result = ToolResult::text(id.clone(), output, is_error);
        self.disk.write(&self.file, |turns| {
            let Some(Turn { uuids, kind: TurnKind::Assistant { blocks, .. }, .. }) = turns.last_mut() else { return };
            uuids.push(line);
            for block in blocks.iter_mut() {
                if let Block::ToolCall { id: call, result: slot, .. } = block
                    && *call == id
                {
                    *slot = Some(result.clone());
                }
            }
        });
        self.emit(ChatEvent::ToolDone { tool_id: id, is_error });
        if self.provider == Provider::Claude {
            self.message = None;
        }
    }

    /// Claude takes every waiting prompt into the running turn: a `queued_command` line each, naming the prompt.
    pub(super) fn take_queued(&mut self) {
        for (prompt, text) in std::mem::take(&mut self.queued) {
            let line = self.line();
            self.write(line, TurnKind::User { text, images: Vec::new() }, |t| t.sent_as = Some(prompt.0.clone()));
            self.turn.push(prompt.clone());
            self.stage(&prompt, PromptStage::Started);
        }
        self.message = None;
    }

    pub(super) fn flush_steers(&mut self) {
        for (prompt, text) in std::mem::take(&mut self.steers) {
            self.user_step(&prompt, text);
        }
    }

    /// Agy's user step for `prompt`, named before it is written, as the hosts layer names it before a tail shows it.
    pub(super) fn user_step(&mut self, prompt: &PromptId, text: String) {
        let step = self.line();
        self.emit(ChatEvent::PromptSettled { prompt: prompt.clone(), uuid: step.clone() });
        self.write(step, TurnKind::User { text, images: Vec::new() }, |_| ());
    }

    /// The streaming message and its next block index, starting a message (`StreamStart`) when none streams.
    pub(super) fn next_index(&mut self) -> (String, u32) {
        let (id, index) = match self.message.take() {
            Some(open) => open,
            None => {
                self.messages += 1;
                let id = match self.provider {
                    Provider::Claude => format!("msg_fake_{:x}_{:04}", self.host, self.messages),
                    Provider::Agy => format!("agy-{}-{:x}-{}", self.session, self.host, self.messages),
                };
                // Claude names the prompts on the turn's first message; agy on every message of the turn.
                let prompts = if self.provider == Provider::Agy || !self.streamed { self.turn.clone() } else { Vec::new() };
                self.streamed = true;
                // Agy's translator streams no effort, so its stand-in doesn't either.
                let effort = self.settings.effort.clone().filter(|_| self.provider == Provider::Claude);
                self.emit(ChatEvent::StreamStart { message_id: id.clone(), model: self.settings.model.clone(), effort, prompts });
                (id, 0)
            }
        };
        self.message = Some((id.clone(), index + 1));
        (id, index)
    }

    pub(super) fn write_block(&mut self, message_id: &str, kind: BlockKind, body: String, call: Option<Call<'_>>) -> String {
        let uuid = self.line();
        let block = match (kind, call) {
            (BlockKind::Thinking, _) => Block::thinking(body),
            (BlockKind::ToolUse, Some(call)) => Block::ToolCall {
                id: call.id.to_owned(),
                name: call.name.to_owned(),
                input_json: call.input_json.to_owned(),
                summary: crate::store::tool_summary(call.name, call.input_json),
                result: None,
            },
            _ => Block::Text { text: body },
        };
        // Claude's store counts a message's lines by API message id; agy's steps carry none.
        let message_ids = match self.provider {
            Provider::Claude => vec![message_id.to_owned()],
            Provider::Agy => Vec::new(),
        };
        let (model, effort) = (self.settings.model.clone(), self.settings.effort.clone());
        let fresh =
            Turn { message_ids: message_ids.clone(), ..self.turn_at(uuid.clone(), TurnKind::Assistant { model, effort, blocks: vec![] }) };
        self.disk.write(&self.file, |turns| {
            if !matches!(turns.last(), Some(Turn { kind: TurnKind::Assistant { .. }, .. })) {
                turns.push(Turn { uuids: Vec::new(), message_ids: Vec::new(), ..fresh });
            }
            if let Some(Turn { uuids, message_ids: ids, fork_uuid, kind: TurnKind::Assistant { blocks, .. }, .. }) = turns.last_mut() {
                uuids.push(uuid.clone());
                ids.extend(message_ids);
                blocks.push(block);
                *fork_uuid = Some(uuid.clone());
            }
        });
        uuid
    }

    /// The line a Claude send writes: the last prompt's uuid, the earlier ones merged into it.
    pub(super) fn line_of(&self, prompts: &[(PromptId, String)]) -> (String, Vec<String>) {
        let ids: Vec<String> = prompts.iter().map(|(p, _)| p.0.clone()).collect();
        let (last, merged) = ids.split_last().map(|(l, m)| (l.clone(), m.to_vec())).unwrap_or_default();
        (last, merged)
    }

    pub(super) fn turn_at(&mut self, uuid: String, kind: TurnKind) -> Turn {
        let at_ms = Some(self.tick());
        Turn {
            uuids: vec![uuid.clone()],
            fork_uuid: Some(uuid.clone()),
            uuid,
            sent_as: None,
            merged_uuids: Vec::new(),
            message_ids: Vec::new(),
            at_ms,
            kind,
        }
    }

    /// Writes a one-line turn, shaped by `edit`.
    pub(super) fn write(&mut self, uuid: String, kind: TurnKind, edit: impl FnOnce(&mut Turn)) {
        let mut turn = self.turn_at(uuid, kind);
        edit(&mut turn);
        self.disk.write(&self.file, |turns| turns.push(turn));
    }
}
