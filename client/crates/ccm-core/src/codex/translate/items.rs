//! The turn's items as one live message (`codex-<turn id>`) of numbered blocks: an agent message's text, a reasoning
//! summary as thinking, and a block per call, named and shaped as the rollout's transcript draws them (`exec_command`,
//! one `apply_patch` per path of a file change in path order, `view_image`, `web__run`, `mcp__<server>__<tool>`, an
//! agent call, and the question an async agent message asks). Deltas stream text; `item/completed`'s snapshot finishes what the deltas missed rather than repeating
//! it.
//!
//! An item's blocks settle on its `item/completed` under its `item.id`, which its rollout line carries
//! (`item_completed`, or for an agent call the raw call's `call_id`, which is the same id), so each retires once the
//! transcript holds that item: never a whole turn at once, since a steer adds items to a turn already on disk. A
//! prompt settles on its user message's id.

use std::collections::HashMap;

use ccm_domain::backend::chat::{AsyncQuestion, BlockKind, ChatEvent, ImageAttachment};
use ccm_domain::backend::transcript::ToolResult;
use claude_code_manager_core::store::codex::{ASK_ASYNC, ask_input, results, spawn_input, web_input};
use serde_json::{Value, json};

use super::{Output, Translator};
use crate::util::str_at;

/// The live message of the running turn.
#[derive(Debug, Default)]
pub(super) struct Stream {
    message: Option<String>,
    next_index: u32,
    items: HashMap<String, Item>,
    /// What the newest block does, for the activity row.
    label: Option<String>,
}

/// One item's blocks and what streamed into its text.
#[derive(Debug, Default)]
struct Item {
    kind: Option<BlockKind>,
    blocks: Vec<u32>,
    text: String,
    /// The reasoning summary part its deltas go to.
    part: i64,
    /// A later summary part began: its first text starts on a new line, as the rollout joins the parts.
    newline: bool,
    stopped: bool,
    completed: bool,
    /// The calls' tool ids, by block, for `ToolDone`.
    tools: Vec<String>,
}

impl Stream {
    pub(super) fn reset(&mut self) {
        *self = Stream::default();
    }

    pub(super) fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("requesting")
    }
}

impl Translator {
    pub(super) fn item_event(&mut self, out: &mut Output, method: &str, params: &Value, now_ms: i64) {
        let Some(turn) = str_at(params, "turnId").map(str::to_owned) else { return };
        if !self.turn.as_ref().is_some_and(|t| t.id.as_deref().is_none_or(|id| id == turn)) {
            return;
        }
        let item = params.get("item").unwrap_or(&Value::Null);
        match method {
            "item/started" => self.item_started(out, &turn, item, now_ms),
            "item/completed" => self.item_completed(out, &turn, item, now_ms),
            "item/commandExecution/outputDelta" => {
                let (Some(id), Some(delta)) = (str_at(params, "itemId"), str_at(params, "delta")) else { return };
                if let Some(call) = self.stream.items.get_mut(id).filter(|c| !c.completed && !delta.is_empty()) {
                    call.text.push_str(delta);
                    out.events.push(ChatEvent::ToolOutputDelta { tool_id: id.to_owned(), text: delta.to_owned() });
                }
            }
            "item/agentMessage/delta" => {
                let (Some(id), Some(delta)) = (str_at(params, "itemId"), str_at(params, "delta")) else { return };
                self.text(out, &turn, id, BlockKind::Text, delta, now_ms);
            }
            "item/reasoning/summaryPartAdded" => {
                if let (Some(id), Some(part)) = (str_at(params, "itemId"), params.get("summaryIndex").and_then(Value::as_i64)) {
                    self.summary_part(id, part);
                }
            }
            "item/reasoning/summaryTextDelta" => {
                let (Some(id), Some(delta)) = (str_at(params, "itemId"), str_at(params, "delta")) else { return };
                if let Some(part) = params.get("summaryIndex").and_then(Value::as_i64) {
                    self.summary_part(id, part);
                }
                self.text(out, &turn, id, BlockKind::Thinking, delta, now_ms);
            }
            _ => {}
        }
    }

    fn item_started(&mut self, out: &mut Output, turn: &str, item: &Value, now_ms: i64) {
        let Some(id) = str_at(item, "id") else { return };
        if str_at(item, "type") == Some("userMessage")
            && let Some(client) = str_at(item, "clientId")
        {
            self.shown(out, client, None);
        }
        if !self.stream.items.contains_key(id) {
            self.open_calls(out, turn, id, item, now_ms);
        }
    }

    fn item_completed(&mut self, out: &mut Output, turn: &str, item: &Value, now_ms: i64) {
        let Some(id) = str_at(item, "id").map(str::to_owned) else { return };
        let kind = str_at(item, "type").unwrap_or_default();
        if kind == "agentMessage" {
            let text = str_at(item, "text").unwrap_or_default();
            if str_at(item, "phase") != Some("commentary")
                && !text.trim().is_empty()
                && let Some(t) = self.turn.as_mut()
            {
                t.answer = Some(text.to_owned());
            }
            out.events.extend(async_note(item, text));
        }
        let settles = match kind {
            "userMessage" => {
                let client = str_at(item, "clientId");
                if let Some(client) = client {
                    self.shown(out, client, Some(&id));
                }
                let prompt = self.turn.as_ref().and_then(|t| t.prompts.iter().find(|(p, _)| Some(p.0.as_str()) == client));
                if let Some((prompt, _)) = prompt {
                    out.events.push(ChatEvent::PromptSettled { prompt: prompt.clone(), uuid: id });
                }
                return;
            }
            "agentMessage" if ask_input(item).is_none() => {
                let text = str_at(item, "text").unwrap_or_default();
                self.finish_text(out, turn, &id, BlockKind::Text, text, now_ms);
                !text.trim().is_empty()
            }
            "reasoning" => {
                let parts: Vec<&str> =
                    item.get("summary").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
                let summary = parts.join("\n");
                self.finish_text(out, turn, &id, BlockKind::Thinking, &summary, now_ms);
                !summary.is_empty()
            }
            kind => {
                let late = matches!(kind, "webSearch" | "imageGeneration") || is_collab_spawn(item);
                if !self.stream.items.contains_key(&id) {
                    self.open_calls(out, turn, &id, item, now_ms);
                } else if late
                    && let Some(call) = self.stream.items.get(&id).filter(|c| !c.stopped)
                    && let (Some(message_id), [index]) = (&self.stream.message, call.blocks.as_slice())
                {
                    let input = match kind {
                        "webSearch" => web_input(item),
                        "imageGeneration" => results::image_gen_input(item),
                        _ => collab_input(item),
                    };
                    if input.as_object().is_some_and(|fields| !fields.is_empty()) {
                        out.events.push(ChatEvent::ToolInput {
                            message_id: message_id.clone(),
                            index: *index,
                            input_json: input.to_string(),
                        });
                    }
                }
                if late {
                    self.stop_item(out, &id);
                }
                let Some(call) = self.stream.items.get_mut(&id).filter(|c| !c.completed) else { return };
                call.completed = true;
                let failed = results::failed(item);
                let streamed = std::mem::take(&mut call.text);
                let mut text = results::text(item, &streamed);
                let images: Vec<_> = if kind == "imageView" && !failed {
                    let preview = str_at(item, "path").and_then(|p| (self.preview)(&file_path(p)));
                    text = if preview.is_some() { String::new() } else { "Image unavailable".to_owned() };
                    preview.into_iter().collect()
                } else if kind == "imageGeneration" && !failed {
                    let mut imgs: Vec<_> =
                        results::images(item).into_iter().map(|i| ImageAttachment { media_type: i.media_type, base64: i.data }).collect();
                    if imgs.is_empty()
                        && let Some(preview) = str_at(item, "savedPath").and_then(|p| (self.preview)(&file_path(p)))
                    {
                        imgs.push(preview);
                    }
                    if imgs.is_empty() && text.is_empty() {
                        text = "Image unavailable".to_owned();
                    }
                    imgs
                } else {
                    results::images(item).into_iter().map(|i| ImageAttachment { media_type: i.media_type, base64: i.data }).collect()
                };
                let text = results::display(text, failed, results::exit_code(item), !images.is_empty());
                for tool_id in &call.tools {
                    let mut result = ToolResult::text(tool_id, &text, failed);
                    result.images.clone_from(&images);
                    out.events.push(ChatEvent::ToolOutput { result });
                    out.events.push(ChatEvent::ToolDone { tool_id: tool_id.clone(), is_error: failed });
                }
                true
            }
        };
        self.stop_item(out, &id);
        if settles && let (Some(message_id), Some(item)) = (self.stream.message.clone(), self.stream.items.get(&id)) {
            for &index in &item.blocks {
                out.events.push(ChatEvent::Settled { message_id: message_id.clone(), index, uuid: id.clone() });
            }
        }
    }

    /// Streams `delta` into item `id`'s text or thinking block, opened on its first text.
    fn text(&mut self, out: &mut Output, turn: &str, id: &str, kind: BlockKind, delta: &str, now_ms: i64) {
        if delta.is_empty() {
            return;
        }
        let index = self.text_block(out, turn, id, kind, now_ms);
        let item = self.stream.items.entry(id.to_owned()).or_default();
        if item.stopped {
            return;
        }
        let text = if std::mem::take(&mut item.newline) { format!("\n{delta}") } else { delta.to_owned() };
        item.text.push_str(&text);
        if let Some(message_id) = self.stream.message.clone() {
            out.events.push(ChatEvent::Delta { message_id, index, text });
        }
    }

    fn summary_part(&mut self, id: &str, part: i64) {
        let item = self.stream.items.entry(id.to_owned()).or_default();
        if part > item.part {
            item.part = part;
            item.newline = !item.text.is_empty();
        }
    }

    /// The snapshot's `text`: what the deltas did not stream is streamed now (an item seen only complete is streamed
    /// whole), and nothing they did is repeated.
    fn finish_text(&mut self, out: &mut Output, turn: &str, id: &str, kind: BlockKind, text: &str, now_ms: i64) {
        let streamed = self.stream.items.get(id).map(|i| i.text.clone()).unwrap_or_default();
        let rest = text.strip_prefix(streamed.as_str()).unwrap_or_default();
        if !rest.is_empty() {
            self.text(out, turn, id, kind, rest, now_ms);
        }
    }

    fn text_block(&mut self, out: &mut Output, turn: &str, id: &str, kind: BlockKind, now_ms: i64) -> u32 {
        if let Some(&index) = self.stream.items.get(id).and_then(|i| i.blocks.first()) {
            return index;
        }
        let message_id = self.message(out, turn);
        let index = self.next_index();
        out.events.push(ChatEvent::BlockStart { message_id, index, block: kind, tool_name: None, tool_id: None });
        let item = self.stream.items.entry(id.to_owned()).or_default();
        item.kind = Some(kind);
        item.blocks.push(index);
        let label = if kind == BlockKind::Thinking { "thinking" } else { "responding" };
        self.stream.label = Some(label.to_owned());
        self.activity(out, Some(label), now_ms);
        index
    }

    /// A block per call, with the input Codex provides on this item.
    fn open_calls(&mut self, out: &mut Output, turn: &str, id: &str, source: &Value, now_ms: i64) {
        let calls = calls(source);
        if calls.is_empty() {
            return;
        }
        let message_id = self.message(out, turn);
        let mut item = Item { kind: Some(BlockKind::ToolUse), ..Item::default() };
        let mut label = String::new();
        for (tool_id, name, input) in calls {
            let index = self.next_index();
            out.events.push(ChatEvent::BlockStart {
                message_id: message_id.clone(),
                index,
                block: BlockKind::ToolUse,
                tool_name: Some(name.clone()),
                tool_id: Some(tool_id.clone()),
            });
            out.events.push(ChatEvent::Delta { message_id: message_id.clone(), index, text: input.to_string() });
            // These can start with no details. Keep their block open for completion.
            let awaits_input =
                matches!(name.as_str(), "web__run" | "image_generation") || is_collab_spawn(source) && input.get("prompt").is_none();
            if !awaits_input {
                out.events.push(ChatEvent::BlockStop { message_id: message_id.clone(), index });
                item.stopped = true;
            }
            item.blocks.push(index);
            item.tools.push(tool_id);
            // Codex has already moved on from a question it does not wait on.
            label = if name == ASK_ASYNC { "responding".to_owned() } else { format!("tool:{name}") };
        }
        self.stream.items.insert(id.to_owned(), item);
        self.stream.label = Some(label.clone());
        self.activity(out, Some(&label), now_ms);
    }

    fn stop_item(&mut self, out: &mut Output, id: &str) {
        let Some(message_id) = self.stream.message.clone() else { return };
        let Some(item) = self.stream.items.get_mut(id).filter(|i| !i.stopped) else { return };
        item.stopped = true;
        for &index in &item.blocks {
            out.events.push(ChatEvent::BlockStop { message_id: message_id.clone(), index });
        }
    }

    /// The turn ended: a block it cut (a Stop mid-message) stops where it got to.
    pub(super) fn end_stream(&mut self, out: &mut Output) {
        let ids: Vec<String> = self.stream.items.keys().cloned().collect();
        let mut stops = Vec::new();
        if let Some(message_id) = self.stream.message.clone() {
            for id in ids {
                if let Some(item) = self.stream.items.get_mut(&id).filter(|i| !i.stopped) {
                    item.stopped = true;
                    stops.extend(item.blocks.iter().map(|&index| ChatEvent::BlockStop { message_id: message_id.clone(), index }));
                }
            }
        }
        stops.sort_by_key(|e| if let ChatEvent::BlockStop { index, .. } = e { *index } else { 0 });
        out.events.extend(stops);
        self.stream.reset();
    }

    /// The turn's live message, started (`StreamStart`, naming its prompts) with its first block.
    fn message(&mut self, out: &mut Output, turn: &str) -> String {
        if let Some(id) = &self.stream.message {
            return id.clone();
        }
        let id = format!("codex-{turn}");
        self.stream.message = Some(id.clone());
        let prompts = self.turn.as_ref().map(|t| t.prompts.iter().map(|(p, _)| p.clone()).collect()).unwrap_or_default();
        let (model, effort) = (self.settings.model.clone(), self.settings.effort.clone());
        out.events.push(ChatEvent::StreamStart { message_id: id.clone(), model, effort, prompts, settles_each: true });
        id
    }

    fn next_index(&mut self) -> u32 {
        let index = self.stream.next_index;
        self.stream.next_index += 1;
        index
    }
}

/// An `agentMessage` posted with `delivery: "async"` (codex 0.177's `AgentMessageThreadItem`) as a note that parks
/// nothing: it never enters the request lock, since the turn goes on whether or not anyone answers its `questions`.
fn async_note(item: &Value, text: &str) -> Option<ChatEvent> {
    if str_at(item, "delivery") != Some("async") {
        return None;
    }
    let questions = item.get("questions").and_then(Value::as_array).into_iter().flatten().filter_map(|q| {
        let title = str_at(q, "title")?.to_owned();
        let options = q.get("options").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
        Some(AsyncQuestion { title, options: options.map(str::to_owned).collect() })
    });
    Some(ChatEvent::AsyncNote { text: text.to_owned(), questions: questions.collect() })
}

/// An item's calls as (tool id, name, input), as the rollout's transcript draws them; none for an item that is no call.
fn calls(item: &Value) -> Vec<(String, String, Value)> {
    let s = |k: &str| str_at(item, k).unwrap_or_default().to_owned();
    let id = s("id");
    match s("type").as_str() {
        "agentMessage" => ask_input(item).map(|input| (id, ASK_ASYNC.into(), input)).into_iter().collect(),
        "commandExecution" => vec![(id, "exec_command".into(), json!({"cmd": script(&s("command")), "cwd": file_path(&s("cwd"))}))],
        "fileChange" => {
            let mut changes: Vec<&Value> = item.get("changes").and_then(Value::as_array).into_iter().flatten().collect();
            changes.sort_by_key(|c| str_at(c, "path").unwrap_or_default().to_owned());
            changes
                .into_iter()
                .enumerate()
                .map(|(k, c)| {
                    let kind = c.pointer("/kind/type").and_then(Value::as_str).unwrap_or_default();
                    let input = json!({"path": str_at(c, "path").unwrap_or_default(), "kind": kind, "unified_diff": str_at(c, "diff").unwrap_or_default()});
                    (format!("{id}#{}", k + 1), "apply_patch".to_owned(), input)
                })
                .collect()
        }
        "imageView" => vec![(id, "view_image".into(), json!({"path": file_path(&s("path"))}))],
        "imageGeneration" => vec![(id, "image_generation".into(), results::image_gen_input(item))],
        "webSearch" => vec![(id, "web__run".into(), web_input(item))],
        "mcpToolCall" => {
            let name = format!("mcp__{}__{}", s("server"), s("tool"));
            vec![(id, name, item.get("arguments").cloned().unwrap_or(Value::Null))]
        }
        "dynamicToolCall" => {
            let name = s("tool");
            let input = item["arguments"].clone();
            let input = if name == "spawn_agent" { spawn_input(input) } else { input };
            vec![(id, name, input)]
        }
        "collabAgentToolCall" => vec![(id, agent_tool(&s("tool")), collab_input(item))],
        // A spawn is announced as the agent it started; its raw call is `spawn_agent` with the task's last path part.
        "subAgentActivity" if s("kind") == "started" && !id.starts_with("subagent-") => {
            let task = s("agentPath").rsplit('/').next().unwrap_or_default().to_owned();
            vec![(id, "spawn_agent".into(), json!({"task_name": task}))]
        }
        _ => Vec::new(),
    }
}

fn is_collab_spawn(item: &Value) -> bool {
    item["type"] == "collabAgentToolCall" && item["tool"] == "spawnAgent"
}

fn collab_input(item: &Value) -> Value {
    if is_collab_spawn(item) { spawn_input(json!({"prompt": item["prompt"]})) } else { json!({}) }
}

/// An agent tool as its raw call is named (`spawnAgent` as `spawn_agent`, `wait` as `wait_agent`).
fn agent_tool(tool: &str) -> String {
    match tool {
        "wait" => "wait_agent".to_owned(),
        other => snake(other),
    }
}

/// A shell command as the rollout's transcript reads it: the script a `<shell> -lc <script>` runs, unquoted.
pub(super) fn script(command: &str) -> String {
    let mut words = command.splitn(3, ' ');
    let (Some(shell), Some(flag), Some(rest)) = (words.next(), words.next(), words.next()) else { return command.to_owned() };
    if !shell.starts_with('/') || !flag.starts_with('-') {
        return command.to_owned();
    }
    match rest.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
        Some(quoted) => quoted.replace("'\\''", "'"),
        None => match rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
            Some(quoted) => quoted.replace("\\\"", "\"").replace("\\\\", "\\"),
            None => rest.to_owned(),
        },
    }
}

/// `file:///work` as `/work`.
pub(super) fn file_path(s: &str) -> String {
    s.strip_prefix("file://").unwrap_or(s).to_owned()
}

/// `spawnAgent` as `spawn_agent`, the raw call's name.
fn snake(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_command_reads_as_its_script() {
        assert_eq!(script("/bin/zsh -lc ls"), "ls");
        assert_eq!(script("/bin/zsh -lc 'cat notes.txt'"), "cat notes.txt");
        assert_eq!(script("/bin/zsh -lc 'echo '\\''hi'\\'''"), "echo 'hi'");
        assert_eq!(script("/bin/bash -c \"echo \\\"x\\\"\""), "echo \"x\"");
        assert_eq!(script("git status"), "git status");
        assert_eq!(snake("spawnAgent"), "spawn_agent");
        assert_eq!(agent_tool("wait"), "wait_agent");
        assert_eq!(agent_tool("closeAgent"), "close_agent");
    }

    #[test]
    fn spawn_agent_passes_only_its_readable_prompt_to_the_transcript() {
        let mut item = json!({"type": "collabAgentToolCall", "id": "s", "tool": "spawnAgent", "prompt": "Check **ordering**."});
        assert_eq!(calls(&item), [("s".into(), "spawn_agent".into(), json!({"prompt": "Check **ordering**."}))]);
        for hidden in [Value::Null, json!(" "), json!("gAAAA"), json!({"encrypted_content": "hidden"})] {
            item["prompt"] = hidden;
            assert_eq!(calls(&item)[0].2, json!({}));
        }
        item["tool"] = json!("wait");
        item["prompt"] = json!("unrelated");
        assert_eq!(calls(&item)[0].2, json!({}));
        let activity = json!({"type": "subAgentActivity", "id": "s", "agentPath": "/root/review", "kind": "started"});
        assert_eq!(calls(&activity)[0].2, json!({"task_name": "review"}));
        let dynamic = json!({"type": "dynamicToolCall", "id": "s", "tool": "spawn_agent", "arguments": {"message": "gAAAA"}});
        assert_eq!(calls(&dynamic)[0].2, json!({}));
    }

    #[test]
    fn a_file_change_is_a_patch_per_path_in_path_order() {
        let item = json!({"type": "fileChange", "id": "e1", "changes": [
            {"path": "/w/b.txt", "kind": {"type": "add"}, "diff": "+b"},
            {"path": "/w/a.txt", "kind": {"type": "update", "move_path": null}, "diff": "@@ -1 +1 @@"},
        ]});
        let made = calls(&item);
        let ids: Vec<&str> = made.iter().map(|(id, ..)| id.as_str()).collect();
        assert_eq!(ids, ["e1#1", "e1#2"]);
        assert_eq!(made[0].2, json!({"path": "/w/a.txt", "kind": "update", "unified_diff": "@@ -1 +1 @@"}));
        assert_eq!(made[1].1, "apply_patch");
    }

    #[test]
    fn an_async_agent_message_is_a_note_with_its_questions_and_a_plain_one_is_none() {
        let item = json!({"type": "agentMessage", "id": "m1", "text": "Pick one", "delivery": "async",
            "questions": [{"title": "Which db?", "options": ["sqlite", "pg"]}, {"title": "Why?"}, {"options": ["x"]}]});
        let questions = vec![
            AsyncQuestion { title: "Which db?".into(), options: vec!["sqlite".into(), "pg".into()] },
            AsyncQuestion { title: "Why?".into(), options: vec![] },
        ];
        assert_eq!(async_note(&item, "Pick one"), Some(ChatEvent::AsyncNote { text: "Pick one".into(), questions }));
        let bare = json!({"type": "agentMessage", "id": "m2", "text": "fyi", "delivery": "async", "questions": null});
        assert_eq!(async_note(&bare, "fyi"), Some(ChatEvent::AsyncNote { text: "fyi".into(), questions: vec![] }));
        assert_eq!(async_note(&json!({"type": "agentMessage", "id": "m3", "text": "done", "delivery": null}), "done"), None);
        assert_eq!(async_note(&json!({"type": "agentMessage", "id": "m4", "text": "done"}), "done"), None);
    }
}
