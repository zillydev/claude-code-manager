//! The main thread's streamed message: `stream_event`s become block events, and each `assistant` line settles the
//! block it holds. Claude sends a block's `assistant` line before that block's `content_block_stop`, so a line that
//! arrives while its block is open is held until the stop (or the next message, or the turn's result).

use std::collections::{BTreeSet, HashMap, VecDeque};

use ccm_domain::backend::chat::{BlockKind, ChatEvent, PromptId};
use serde_json::Value;

use crate::util::str_at;

#[derive(Default)]
pub(super) struct Stream {
    message_id: String,
    /// Blocks started and forwarded but not stopped; a block of a type ccm does not draw never opens.
    open: BTreeSet<u32>,
    /// Indexes in the order their blocks stopped; the n-th `assistant` line of the message settles the n-th.
    stops: Vec<u32>,
    matched: usize,
    /// `assistant` uuids that arrived before their block's stop.
    deferred: VecDeque<String>,
    /// Lines settled for messages that were never streamed, by message id.
    unstreamed: HashMap<String, u32>,
}

impl Stream {
    /// One `stream_event`'s `event`; `line` carries the prompts a turn's first message answers, `effort` the one it
    /// is answered at.
    pub(super) fn event(&mut self, event: &Value, line: &Value, effort: Option<&str>, out: &mut Vec<ChatEvent>) {
        let index = event.get("index").and_then(Value::as_u64).and_then(|i| u32::try_from(i).ok());
        match str_at(event, "type") {
            Some("message_start") => {
                let Some(message) = event.get("message") else { return };
                let Some(id) = str_at(message, "id") else { return };
                self.flush(out);
                *self = Stream { message_id: id.to_string(), unstreamed: std::mem::take(&mut self.unstreamed), ..Stream::default() };
                let prompts = line
                    .get("user_message_uuids")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(|u| PromptId(u.to_string())).collect())
                    .unwrap_or_default();
                let model = str_at(message, "model").map(str::to_string);
                let effort = effort.map(str::to_string);
                out.push(ChatEvent::StreamStart { message_id: id.to_string(), model, effort, prompts, settles_each: false });
            }
            Some("content_block_start") => {
                let (Some(index), Some(block)) = (index, event.get("content_block")) else { return };
                let (kind, tool_name, tool_id) = match str_at(block, "type") {
                    Some("text") => (BlockKind::Text, None, None),
                    Some("thinking") => (BlockKind::Thinking, None, None),
                    Some("tool_use") => match (str_at(block, "name"), str_at(block, "id")) {
                        (Some(name), Some(id)) => (BlockKind::ToolUse, Some(name.to_string()), Some(id.to_string())),
                        _ => return,
                    },
                    _ => return,
                };
                self.open.insert(index);
                out.push(ChatEvent::BlockStart { message_id: self.message_id.clone(), index, block: kind, tool_name, tool_id });
            }
            Some("content_block_delta") => {
                let (Some(index), Some(delta)) = (index, event.get("delta")) else { return };
                if !self.open.contains(&index) {
                    return;
                }
                let field = match str_at(delta, "type") {
                    Some("text_delta") => "text",
                    Some("thinking_delta") => "thinking",
                    Some("input_json_delta") => "partial_json",
                    _ => return,
                };
                if let Some(text) = str_at(delta, field).filter(|t| !t.is_empty()) {
                    out.push(ChatEvent::Delta { message_id: self.message_id.clone(), index, text: text.to_string() });
                }
            }
            Some("content_block_stop") => {
                let Some(index) = index else { return };
                if !self.open.remove(&index) {
                    return;
                }
                self.stops.push(index);
                out.push(ChatEvent::BlockStop { message_id: self.message_id.clone(), index });
                if self.matched < self.stops.len()
                    && let Some(uuid) = self.deferred.pop_front()
                {
                    self.settle(uuid, out);
                }
            }
            _ => {}
        }
    }

    /// A main-thread `assistant` line holding one drawn block of `message_id`.
    pub(super) fn assistant(&mut self, uuid: &str, message_id: &str, out: &mut Vec<ChatEvent>) {
        if message_id != self.message_id {
            let count = self.unstreamed.entry(message_id.to_string()).or_default();
            let index = *count;
            *count += 1;
            return out.push(ChatEvent::Settled { message_id: message_id.to_string(), index, uuid: uuid.to_string() });
        }
        if self.matched >= self.stops.len() && !self.open.is_empty() {
            return self.deferred.push_back(uuid.to_string());
        }
        self.settle(uuid.to_string(), out);
    }

    /// Settles what is still held: at the next message and at the turn's result. A held line's block that never
    /// stopped is stopped first, so a block is always stopped before it settles.
    pub(super) fn flush(&mut self, out: &mut Vec<ChatEvent>) {
        while let Some(uuid) = self.deferred.pop_front() {
            if self.matched >= self.stops.len()
                && let Some(index) = self.open.pop_first()
            {
                self.stops.push(index);
                out.push(ChatEvent::BlockStop { message_id: self.message_id.clone(), index });
            }
            self.settle(uuid, out);
        }
    }

    /// The turn ended: nothing streams until the next `message_start`.
    pub(super) fn end_turn(&mut self, out: &mut Vec<ChatEvent>) {
        self.flush(out);
        *self = Stream::default();
    }

    fn settle(&mut self, uuid: String, out: &mut Vec<ChatEvent>) {
        let index = self.stops.get(self.matched).copied().unwrap_or_else(|| u32::try_from(self.matched).unwrap_or(u32::MAX));
        self.matched += 1;
        out.push(ChatEvent::Settled { message_id: self.message_id.clone(), index, uuid });
    }
}
