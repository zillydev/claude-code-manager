//! The main thread's streamed message: `stream_event`s become block events, and each `assistant` line settles the
//! block it holds. Bash streams provisional JSON for the expanded card. Its header waits for the input Claude
//! saves and the block stop, whichever arrives last.

use std::collections::{BTreeMap, HashMap};

use ccm_domain::backend::chat::{BlockKind, ChatEvent, PromptId};
use serde_json::Value;

use crate::util::str_at;

struct OpenBlock {
    tool_id: Option<String>,
    bash: bool,
    uuid: Option<String>,
}

#[derive(Default)]
pub(super) struct Stream {
    message_id: String,
    open: BTreeMap<u32, OpenBlock>,
    /// Stops still awaiting a line. Calls match by tool id, other blocks in stop order.
    stopped: Vec<(u32, OpenBlock)>,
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
                let bash = tool_name.as_deref() == Some("Bash");
                self.open.insert(index, OpenBlock { tool_id: tool_id.clone(), bash, uuid: None });
                out.push(ChatEvent::BlockStart { message_id: self.message_id.clone(), index, block: kind, tool_name, tool_id });
            }
            Some("content_block_delta") => {
                let (Some(index), Some(delta)) = (index, event.get("delta")) else { return };
                if !self.open.contains_key(&index) {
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
                let Some(block) = self.open.remove(&index) else { return };
                if let Some(uuid) = block.uuid {
                    self.complete(index, uuid, out);
                } else {
                    if !block.bash {
                        out.push(ChatEvent::BlockStop { message_id: self.message_id.clone(), index });
                    }
                    self.stopped.push((index, block));
                }
            }
            Some("message_stop") => self.flush_stops(out),
            _ => {}
        }
    }

    /// A main-thread `assistant` line holding one drawn block of `message_id`.
    pub(super) fn assistant(&mut self, uuid: &str, message_id: &str, block: &Value, out: &mut Vec<ChatEvent>) {
        if message_id != self.message_id {
            let count = self.unstreamed.entry(message_id.to_string()).or_default();
            let index = *count;
            *count += 1;
            return out.push(ChatEvent::Settled { message_id: message_id.to_string(), index, uuid: uuid.to_string() });
        }
        let tool_id = if str_at(block, "type") == Some("tool_use") {
            let Some(id) = str_at(block, "id") else { return };
            Some(id)
        } else {
            None
        };
        let (index, bash, stopped) = if let Some(at) = self.stopped.iter().position(|(_, b)| b.tool_id.as_deref() == tool_id) {
            let (index, b) = self.stopped.remove(at);
            (index, b.bash, true)
        } else {
            let Some((&index, b)) = self.open.iter_mut().find(|(_, b)| b.uuid.is_none() && b.tool_id.as_deref() == tool_id) else {
                return;
            };
            b.uuid = Some(uuid.to_owned());
            (index, b.bash, false)
        };
        if bash
            && str_at(block, "name") == Some("Bash")
            && let Some(input) = block.get("input").filter(|v| v.is_object())
        {
            out.push(ChatEvent::ToolInput { message_id: message_id.to_owned(), index, input_json: input.to_string() });
        }
        if stopped {
            if bash {
                self.complete(index, uuid.to_owned(), out);
            } else {
                out.push(ChatEvent::Settled { message_id: message_id.to_owned(), index, uuid: uuid.to_owned() });
            }
        }
    }

    fn complete(&self, index: u32, uuid: String, out: &mut Vec<ChatEvent>) {
        out.push(ChatEvent::BlockStop { message_id: self.message_id.clone(), index });
        out.push(ChatEvent::Settled { message_id: self.message_id.clone(), index, uuid });
    }

    /// With no assistant line by the end of the message, the streamed input stands.
    fn flush_stops(&mut self, out: &mut Vec<ChatEvent>) {
        for (index, block) in self.stopped.drain(..) {
            if block.bash {
                out.push(ChatEvent::BlockStop { message_id: self.message_id.clone(), index });
            }
        }
    }

    pub(super) fn flush(&mut self, out: &mut Vec<ChatEvent>) {
        self.flush_stops(out);
        for (index, block) in std::mem::take(&mut self.open) {
            if let Some(uuid) = block.uuid {
                self.complete(index, uuid, out);
            }
        }
    }

    /// The turn ended: nothing streams until the next `message_start`.
    pub(super) fn end_turn(&mut self, out: &mut Vec<ChatEvent>) {
        self.flush(out);
        *self = Stream::default();
    }
}
