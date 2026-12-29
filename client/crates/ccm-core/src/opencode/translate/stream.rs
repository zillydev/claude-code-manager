//! The open turn's messages as blocks. The service names a part by its message and its place there, which is the row it
//! becomes, so each block is settled as it starts and leaves when the transcript holds its finished part.

use ccm_domain::backend::chat::{BlockKind, ChatEvent};
use claude_code_manager_core::session::render::ToolResultUpdate;
use claude_code_manager_core::store::opencode::call::shown;
use claude_code_manager_core::store::opencode::ids::part_uuid;
use serde_json::{Value, json};

use super::family::jobs_of;
use super::output::Shell;
use super::turn::{Owner, retry_cause};
use super::{Out, Translator};
use crate::opencode::api::ModelRef;
use crate::store::tool_result;
use crate::util::str_at;

/// How many tries the service makes of one model call.
const RETRIES: u32 = 11;

#[derive(Debug, Default)]
pub(super) struct Stream {
    messages: Vec<Message>,
    /// What the newest block does, for the activity row.
    label: Option<String>,
    /// The commands of its calls that run.
    pub shells: Vec<Shell>,
}

#[derive(Debug)]
struct Message {
    id: String,
    /// In order of arrival, which is each part's index.
    parts: Vec<Part>,
}

/// What names a part in the events: the service counts texts and reasonings apart.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Key {
    Text(u64),
    Reasoning(u64),
    Call(String),
}

#[derive(Debug)]
struct Part {
    key: Key,
    text: String,
    /// The pieces heard since the stream opened, and where in `text` they begin; `None` until that is certain.
    heard: String,
    from: Option<usize>,
    /// Its block is closed, or was never drawn as the transcript held it already.
    stopped: bool,
    /// The call's outcome is known.
    done: bool,
}

impl Part {
    fn new(key: Key) -> Part {
        Part { key, text: String::new(), heard: String::new(), from: Some(0), stopped: false, done: false }
    }

    fn kind(&self) -> BlockKind {
        match self.key {
            Key::Text(_) => BlockKind::Text,
            Key::Reasoning(_) => BlockKind::Thinking,
            Key::Call(_) => BlockKind::ToolUse,
        }
    }

    /// What `piece` adds to the text. Pieces carry no place, so after a dropped stream they are laid over what was read
    /// at the longest overlap; until one is certain they may still all be known.
    fn hear(&mut self, piece: &str) -> String {
        self.heard.push_str(piece);
        let fits = |at: &usize| {
            self.text.is_char_boundary(*at) && {
                let known = &self.text[*at..];
                self.heard.starts_with(known) || known.starts_with(self.heard.as_str())
            }
        };
        let from = self.from.unwrap_or_else(|| (0..self.text.len()).find(fits).unwrap_or(self.text.len()));
        let known = self.text.len() - from;
        let Some(new) = self.heard.get(known..).filter(|new| !new.is_empty()) else { return String::new() };
        let new = new.to_owned();
        self.from = Some(from);
        self.text.push_str(&new);
        new
    }

    /// What `whole`, the text as far as somebody read it, adds.
    fn read(&mut self, whole: &str) -> String {
        let new = whole.strip_prefix(self.text.as_str()).unwrap_or_default().to_owned();
        self.text.push_str(&new);
        new
    }
}

impl Stream {
    pub fn reset(&mut self) {
        *self = Stream::default();
    }

    /// Whether the turn asked the model nothing yet.
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("requesting")
    }

    /// The event stream ended: pieces will be missing.
    pub fn interrupted(&mut self) {
        for part in self.messages.iter_mut().flat_map(|m| &mut m.parts) {
            (part.from, part.heard) = (None, String::new());
        }
        self.shells.iter_mut().for_each(|s| s.asking = false);
    }

    /// The input of a call, for its card.
    pub fn input(&self, message: &str, call: &str) -> Option<&str> {
        let message = self.messages.iter().find(|m| m.id == message)?;
        message.parts.iter().find(|p| matches!(&p.key, Key::Call(id) if id == call)).map(|p| p.text.as_str())
    }

    /// The turn ended: what it cut stops where it got to.
    pub fn end(&mut self, out: &mut Out) {
        for message in &self.messages {
            for (index, _) in message.parts.iter().enumerate().filter(|(_, p)| !p.stopped) {
                out.events.push(ChatEvent::BlockStop { message_id: message.id.clone(), index: index_of(index) });
            }
        }
        self.reset();
    }

    /// Whether `call` of `message` has no outcome yet.
    pub fn runs(&self, message: &str, call: &str) -> bool {
        self.find(message, &Key::Call(call.to_owned())).is_some_and(|(at, part)| !self.messages[at].parts[part].done)
    }

    /// The id `call` of `message` has in the transcript. The provider's own repeats from one message to the next.
    pub fn tool_id(&self, message: &str, call: &str) -> Option<String> {
        let (_, part) = self.find(message, &Key::Call(call.to_owned()))?;
        Some(part_uuid(message, part).to_string())
    }

    fn at(&self, message: &str) -> Option<usize> {
        self.messages.iter().position(|m| m.id == message)
    }

    /// The message and place of a part known.
    fn find(&self, message: &str, key: &Key) -> Option<(usize, usize)> {
        let at = self.at(message)?;
        self.messages[at].parts.iter().position(|p| p.key == *key).map(|part| (at, part))
    }
}

fn index_of(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

fn key(kind: &str, data: &Value) -> Key {
    let ordinal = data["ordinal"].as_u64().unwrap_or(0);
    if kind == "reasoning" { Key::Reasoning(ordinal) } else { Key::Text(ordinal) }
}

impl Translator {
    /// An event of the open turn's own work.
    pub(super) fn turn_event(&mut self, out: &mut Out, kind: &str, data: &Value, now: i64) {
        let message = str_at(data, "assistantMessageID").unwrap_or_default();
        match kind {
            "step.started" => self.message(out, message, &data["model"]),
            "step.failed" => self.stop_message(out, message),
            "step.ended" => {
                if let Some(turn) = &mut self.turn {
                    let count = |k: &str| data["tokens"][k].as_u64().unwrap_or(0);
                    turn.tokens += count("output") + count("reasoning");
                }
                let next = if str_at(data, "finish") == Some("tool-calls") { "requesting" } else { self.stream.label() }.to_owned();
                self.label(out, &next, now);
            }
            "retry.scheduled" => {
                let activity = ccm_domain::backend::chat::Activity {
                    label: Some("retrying".into()),
                    since_ms: Some(now),
                    retry: data["attempt"].as_u64().and_then(|a| u32::try_from(a).ok()).map(|a| (a, RETRIES)),
                    retry_at_ms: data["at"].as_i64(),
                    retry_cause: Some(retry_cause(&data["error"]).to_owned()),
                    tokens: self.turn.as_ref().map(|t| t.tokens).filter(|t| *t > 0),
                    ..Default::default()
                };
                out.events.push(ChatEvent::Activity { activity });
            }
            "compaction.started" => self.label(out, "compacting", now),
            "compaction.ended" => self.label(out, "requesting", now),
            "compaction.failed" => {
                self.compaction_failed(str_at(data, "inputID").unwrap_or_default(), data);
                self.label(out, "requesting", now);
            }
            "tool.input.started" => {
                let call = str_at(data, "id").unwrap_or_default();
                self.open_part(out, message, Key::Call(call.to_owned()), str_at(data, "name"), now);
            }
            "tool.called" => self.call_input(out, message, data, &data["input"]),
            "tool.progress" => self.call_started(out, message, data, now),
            "tool.success" | "tool.failed" => {
                // As its row will hold it.
                let mut state = data.clone();
                state["status"] = json!(if kind == "tool.success" { "completed" } else { "error" });
                self.call_done(out, message, data, &state);
            }
            _ => {
                if let Some((kind @ ("text" | "reasoning"), what)) = kind.split_once('.') {
                    self.text_event(out, message, key(kind, data), what, data, now);
                }
            }
        }
    }

    fn label(&mut self, out: &mut Out, label: &str, now: i64) {
        self.stream.label = Some(label.to_owned());
        self.activity(out, Some(label), now);
    }

    /// A message of the turn; one said to start again is a try that streamed nothing.
    fn message(&mut self, out: &mut Out, id: &str, model: &Value) {
        if self.stream.at(id).is_some() {
            return;
        }
        self.stream.messages.push(Message { id: id.to_owned(), parts: Vec::new() });
        let model = ModelRef::read(model);
        out.events.push(ChatEvent::StreamStart {
            message_id: id.to_owned(),
            model: model.as_ref().map(ModelRef::name),
            effort: model.and_then(|m| m.variant),
            prompts: self.turn.iter().flat_map(|t| &t.prompts).map(|t| t.prompt.clone()).collect(),
            settles_each: true,
        });
    }

    /// Opens a block for a part that is not known. Its row is known at once.
    fn open_part(&mut self, out: &mut Out, message: &str, key: Key, tool: Option<&str>, now: i64) {
        let Some(at) = self.stream.at(message) else { return };
        let parts = &mut self.stream.messages[at].parts;
        if parts.iter().any(|p| p.key == key) {
            return;
        }
        let part = Part::new(key);
        let (index, block) = (parts.len(), part.kind());
        parts.push(part);
        let (message_id, uuid) = (message.to_owned(), part_uuid(message, index).to_string());
        out.events.push(ChatEvent::BlockStart {
            message_id: message_id.clone(),
            index: index_of(index),
            block,
            tool_name: tool.map(str::to_owned),
            tool_id: (block == BlockKind::ToolUse).then(|| uuid.clone()),
        });
        out.events.push(ChatEvent::Settled { message_id, index: index_of(index), uuid });
        let label = match block {
            BlockKind::Text => "responding".to_owned(),
            BlockKind::Thinking => "thinking".to_owned(),
            BlockKind::ToolUse => format!("tool:{}", tool.unwrap_or("tool")),
        };
        self.label(out, &label, now);
    }

    fn text_event(&mut self, out: &mut Out, message: &str, key: Key, what: &str, data: &Value, now: i64) {
        if what == "started" {
            return self.open_part(out, message, key, None, now);
        }
        let Some((at, index)) = self.stream.find(message, &key) else { return };
        let part = &mut self.stream.messages[at].parts[index];
        if part.stopped {
            return;
        }
        match what {
            "delta" => {
                let new = part.hear(str_at(data, "delta").unwrap_or_default());
                self.grow(out, at, index, new);
            }
            "ended" => {
                let new = part.read(str_at(data, "text").unwrap_or_default());
                self.grow(out, at, index, new);
                self.stop_part(out, at, index);
            }
            _ => {}
        }
    }

    fn grow(&mut self, out: &mut Out, at: usize, index: usize, text: String) {
        if !text.is_empty() {
            out.events.push(ChatEvent::Delta { message_id: self.stream.messages[at].id.clone(), index: index_of(index), text });
        }
    }

    fn stop_part(&mut self, out: &mut Out, at: usize, index: usize) {
        let part = &mut self.stream.messages[at].parts[index];
        if std::mem::replace(&mut part.stopped, true) {
            return;
        }
        if let (Key::Text(_), Some(turn)) = (&part.key, self.turn.as_mut().filter(|_| !part.text.trim().is_empty())) {
            turn.answer = Some(part.text.clone());
        }
        out.events.push(ChatEvent::BlockStop { message_id: self.stream.messages[at].id.clone(), index: index_of(index) });
    }

    /// The model call failed or was cut: nothing more comes of its message, though its calls still say how they ended.
    fn stop_message(&mut self, out: &mut Out, message: &str) {
        let Some(at) = self.stream.at(message) else { return };
        for index in 0..self.stream.messages[at].parts.len() {
            self.stop_part(out, at, index);
        }
    }

    fn call_part(&self, message: &str, data: &Value) -> Option<(usize, usize)> {
        self.stream.find(message, &Key::Call(str_at(data, "id")?.to_owned()))
    }

    /// The input the call runs with, which comes whole.
    fn call_input(&mut self, out: &mut Out, message: &str, data: &Value, input: &Value) {
        let Some((at, index)) = self.call_part(message, data) else { return };
        let part = &mut self.stream.messages[at].parts[index];
        if part.stopped {
            return;
        }
        // The row of a call the service could not make holds no input either.
        part.text = if input.is_object() { input.to_string() } else { "{}".to_owned() };
        let input_json = part.text.clone();
        let message_id = self.stream.messages[at].id.clone();
        out.events.push(ChatEvent::ToolInput { message_id, index: index_of(index), input_json });
        self.stop_part(out, at, index);
    }

    /// The call ended as `state` says, in the form a stored call has.
    fn call_done(&mut self, out: &mut Out, message: &str, data: &Value, state: &Value) {
        let Some(call) = str_at(data, "id") else { return };
        self.close_call_cards(out, message, call);
        self.call_input(out, message, data, &state["input"]);
        let tool_id = self.stream.tool_id(message, call);
        self.jobs_started(out, tool_id.as_deref(), &state["metadata"]);
        let (Some(tool_id), Some((at, index))) = (tool_id, self.call_part(message, data)) else { return };
        self.stream.shells.retain(|s| s.tool_id != tool_id);
        let Some(shown) = shown(state, &self.media) else { return };
        if std::mem::replace(&mut self.stream.messages[at].parts[index].done, true) {
            return;
        }
        let result = tool_result(&ToolResultUpdate {
            tool_use_id: tool_id.clone(),
            text: shown.text,
            is_error: shown.is_error,
            images: shown.images,
            file_changes: shown.file_changes.map(|c| *c),
        });
        out.events.push(ChatEvent::ToolOutput { result });
        out.events.push(ChatEvent::ToolDone { tool_id, is_error: shown.is_error });
    }

    /// Makes the blocks of one stored message equal its row. A part that finished unheard is left to the transcript.
    pub(super) fn reply_row(&mut self, out: &mut Out, row: &Value, now: i64) {
        let Some(message) = str_at(row, "id") else { return };
        let over = ["streamed", "completed"].iter().any(|k| !row["time"][k].is_null()) || !row["error"].is_null();
        let (mut texts, mut reasonings) = (0, 0);
        self.message(out, message, &row["model"]);
        for part in row["content"].as_array().into_iter().flatten() {
            let next = |count: &mut u64| std::mem::replace(count, *count + 1);
            let kind = str_at(part, "type").unwrap_or_default();
            let key = match kind {
                "text" => Key::Text(next(&mut texts)),
                "reasoning" => Key::Reasoning(next(&mut reasonings)),
                "tool" => Key::Call(str_at(part, "id").unwrap_or_default().to_owned()),
                _ => continue,
            };
            let state = &part["state"];
            let finished = match kind {
                "tool" => matches!(str_at(state, "status"), Some("completed" | "error")),
                _ => over || !part["time"]["completed"].is_null(),
            };
            if self.stream.find(message, &key).is_none() {
                if finished {
                    self.leave_to_transcript(message, key, part);
                    if kind == "tool" {
                        let tool_id = self.stream.tool_id(message, str_at(part, "id").unwrap_or_default());
                        self.jobs_started(out, tool_id.as_deref(), &state["metadata"]);
                    }
                    continue;
                }
                self.open_part(out, message, key.clone(), str_at(part, "name"), now);
                if let Some((at, index)) = self.stream.find(message, &key) {
                    self.stream.messages[at].parts[index].from = None;
                }
            }
            if kind == "tool" {
                self.stored_call(out, message, part, finished, now);
            } else if let Some((at, index)) = self.stream.find(message, &key).filter(|(at, i)| !self.stream.messages[*at].parts[*i].stopped)
            {
                let new = self.stream.messages[at].parts[index].read(str_at(part, "text").unwrap_or_default());
                self.grow(out, at, index, new);
                if finished {
                    self.stop_part(out, at, index);
                }
            }
        }
        if over {
            self.stop_message(out, message);
        }
    }

    /// The jobs that a reply of a turn not shown here started, which may run on. `owner`: whose that turn was.
    pub(super) fn reply_jobs(&mut self, out: &mut Out, row: &Value, owner: Owner) {
        let Some(message) = str_at(row, "id") else { return };
        let parts = row["content"].as_array().into_iter().flatten().enumerate();
        for (index, part) in parts.filter(|(_, p)| str_at(p, "type") == Some("tool")) {
            let metadata = &part["state"]["metadata"];
            self.jobs_started(out, Some(&part_uuid(message, index).to_string()), metadata);
            self.family.remember(jobs_of(metadata), owner);
        }
    }

    fn leave_to_transcript(&mut self, message: &str, key: Key, part: &Value) {
        let Some(at) = self.stream.at(message) else { return };
        let text = str_at(part, "text").unwrap_or_default().to_owned();
        if let (Key::Text(_), Some(turn)) = (&key, self.turn.as_mut().filter(|_| !text.trim().is_empty())) {
            turn.answer = Some(text.clone());
        }
        self.stream.messages[at].parts.push(Part { text, stopped: true, done: true, ..Part::new(key) });
    }

    fn stored_call(&mut self, out: &mut Out, message: &str, part: &Value, finished: bool, now: i64) {
        let state = &part["state"];
        if str_at(state, "status") != Some("streaming") {
            self.call_input(out, message, part, &state["input"]);
        }
        if finished {
            self.call_done(out, message, part, state);
        } else {
            let data = json!({"id": part["id"], "metadata": state["metadata"]});
            self.call_started(out, message, &data, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after_a_drop(read: &str) -> Part {
        Part { text: read.to_owned(), from: None, ..Part::new(Key::Text(0)) }
    }

    #[test]
    fn a_piece_heard_after_a_drop_joins_what_was_read_once() {
        let mut part = after_a_drop("one two three ");
        let heard: Vec<String> = ["two ", "three ", "four ", "five "].iter().map(|p| part.hear(p)).collect();
        assert_eq!(heard, ["", "", "four ", "five "], "the first two were read already");
        assert_eq!(part.text, "one two three four five ");
        let mut behind = after_a_drop("one two");
        assert_eq!((behind.hear(" three"), behind.hear(" four")), (" three".into(), " four".into()), "no overlap at all");
        let mut within = after_a_drop("ab");
        assert_eq!((within.hear("bc"), within.text.as_str()), ("c".into(), "abc"), "a piece half read");
        let mut wide = after_a_drop("né");
        assert_eq!(wide.hear("é!"), "!", "a letter of two bytes is not cut");
    }

    #[test]
    fn a_text_heard_from_its_start_needs_no_guess() {
        let mut part = Part::new(Key::Text(0));
        assert_eq!((part.hear("aa"), part.hear("aa")), ("aa".into(), "aa".into()), "repeated text is not an overlap");
        assert_eq!(part.read("aaaabb"), "bb", "a read ahead of the stream");
        assert_eq!((part.hear("b"), part.hear("b"), part.hear("c")), (String::new(), String::new(), "c".into()));
        assert_eq!(part.read("aa"), "", "a read behind it");
        assert_eq!(part.text, "aaaabbc");
    }
}
