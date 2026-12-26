//! `session/update` notifications and prompt replies: the live message's blocks, tool calls, settings, commands, usage,
//! detached work, and the end of a turn.

use std::collections::HashSet;

use ccm_domain::backend::chat::{
    Applied, BlockKind, ChatEvent, ModelChoice, PromptStage, RunState, SlashCommand, TurnFailure, collapse_levels,
};
use ccm_domain::machines::host::AgyWire;
use serde_json::Value;

use super::{Output, Translator, Turn, failure, raw_input, refused, rpc, stage};
use crate::util::str_at;

/// The live message: agy names none, so each turn (or stretch of detached work) is one message of numbered blocks.
#[derive(Debug, Default)]
pub(super) struct Stream {
    count: u64,
    message: Option<String>,
    /// The open text or thinking block.
    block: Option<(u32, BlockKind)>,
    next_index: u32,
    /// Tool calls already shown, kept across messages: a call started in a turn may finish in detached work.
    tools: HashSet<String>,
    done: HashSet<String>,
    /// Tool blocks left open until a later update brings their input: (tool id, message, index).
    unstopped: Vec<(String, String, u32)>,
    /// The model call that streamed last ended (`usage_update`) and nothing streamed since.
    call_ended: bool,
}

impl Translator {
    pub(super) fn on_update(&mut self, out: &mut Output, update: &Value, now_ms: i64) {
        let kind = str_at(update, "sessionUpdate").unwrap_or_default();
        match kind {
            "agent_message_chunk" | "agent_thought_chunk" => {
                let Some(text) = update.get("content").filter(|c| str_at(c, "type") == Some("text")).and_then(|c| str_at(c, "text")) else {
                    return;
                };
                let resumed = std::mem::take(&mut self.stream.call_ended);
                let block = if kind == "agent_message_chunk" { BlockKind::Text } else { BlockKind::Thinking };
                self.detach_if_idle(out, now_ms);
                let opens = self.stream.block.is_none_or(|(_, open)| open != block);
                let index = self.open_block(out, block, now_ms);
                // A block of the same kind left open across the ended call takes the chunk without opening: the row
                // names the stream again here.
                if resumed && !opens {
                    let label = self.label();
                    self.activity(out, label, now_ms);
                }
                if block == BlockKind::Text
                    && let Some(turn) = self.turn.as_mut()
                {
                    turn.text.push_str(text);
                }
                let message_id = self.stream.message.clone().unwrap_or_default();
                out.events.push(ChatEvent::Delta { message_id, index, text: text.to_string() });
            }
            "tool_call" | "tool_call_update" => {
                let Some(id) = str_at(update, "toolCallId").map(str::to_string) else { return };
                self.detach_if_idle(out, now_ms);
                if !self.stream.tools.contains(&id) {
                    self.stream.call_ended = false;
                    self.start_tool(out, &id, update, now_ms);
                } else if let Some(input) = raw_input(update) {
                    self.stop_tool(out, &id, Some(input));
                }
                let status = str_at(update, "status").unwrap_or_default();
                if matches!(status, "completed" | "failed") && self.stream.done.insert(id.clone()) {
                    self.stop_tool(out, &id, None);
                    out.events.push(ChatEvent::ToolDone { tool_id: id, is_error: status == "failed" });
                    // The last call running ended: the row stops naming it.
                    if self.stream.tools.iter().all(|t| self.stream.done.contains(t)) {
                        let label = self.label();
                        self.activity(out, label, now_ms);
                    }
                }
            }
            // The plan lives in the session's database; the contract has no live surface for it.
            "plan" => self.detach_if_idle(out, now_ms),
            "usage_update" => {
                if let Some(ended) = self.continuation.step(AgyWire::Usage) {
                    self.end_message(out);
                    out.events.push(ended);
                    self.activity(out, None, now_ms);
                } else if let Some(turn) = &self.turn {
                    // A model call ended: a steer's reply comes from a later one, so it opens a block below the steer.
                    self.stream.call_ended = true;
                    if turn.steered() {
                        self.close_block(out);
                    }
                    let label = self.label();
                    self.activity(out, label, now_ms);
                }
            }
            "current_mode_update" => {
                let mode = str_at(update, "currentModeId").or_else(|| str_at(update, "modeId")).map(str::to_string);
                let mode = mode.or_else(|| self.settings.mode.clone());
                self.set(out, Applied { mode, ..self.settings.clone() });
            }
            "config_option_update" => self.config_options(out, update),
            "available_commands_update" => {
                let commands = update.get("availableCommands").and_then(Value::as_array).cloned().unwrap_or_default();
                self.info.commands = commands
                    .iter()
                    .filter_map(|c| {
                        Some(SlashCommand {
                            name: str_at(c, "name")?.trim_start_matches('/').to_string(),
                            description: str_at(c, "description").unwrap_or_default().to_string(),
                            argument_hint: c.pointer("/input/hint").and_then(Value::as_str).map(str::to_string),
                            aliases: Vec::new(),
                            // ACP's list is the CLI's own commands and skills and names no folder's: a session in another
                            // folder (or never hosted) is offered the same ones.
                            builtin: true,
                        })
                    })
                    .collect();
                if self.live() {
                    out.events.push(ChatEvent::Info { info: self.info.clone() });
                }
            }
            "session_info_update" => {
                if self.live()
                    && let Some(name) = str_at(update, "title").map(str::trim).filter(|t| !t.is_empty())
                {
                    out.events.push(ChatEvent::Named { name: name.to_owned() });
                }
            }
            // `user_message_chunk` only replays history.
            _ => {}
        }
    }

    /// A steer went into the running turn: when the model call that streamed last already ended, its reply comes from a
    /// later one, so the block it left open closes now.
    pub(super) fn steer_sent(&mut self, out: &mut Output) {
        if self.stream.call_ended {
            self.close_block(out);
        }
    }

    /// Work reported with no prompt RPC in flight outlived its turn (a background command, a subagent).
    pub(super) fn detach_if_idle(&mut self, out: &mut Output, now_ms: i64) {
        if !self.live() {
            return;
        }
        if let Some(started) = self.continuation.step(AgyWire::Work) {
            out.events.push(started);
            self.activity(out, Some("background"), now_ms);
        }
    }

    /// What the row names: a model call that ended with no stream since reads as waiting for the next one (so an open
    /// turn waiting on background work says so), whatever block it left open.
    fn label(&self) -> Option<&'static str> {
        match self.stream.block {
            _ if self.stream.call_ended && !self.continuation.is_detached() => Some("requesting"),
            Some((_, BlockKind::Thinking)) => Some("thinking"),
            Some((_, BlockKind::Text)) => Some("responding"),
            _ if self.continuation.is_detached() => Some("background"),
            _ => Some("requesting"),
        }
    }

    fn ensure_message(&mut self, out: &mut Output) -> String {
        if let Some(id) = &self.stream.message {
            return id.clone();
        }
        self.stream.count += 1;
        let id = format!("agy-{}-{}", self.session.as_deref().unwrap_or("new"), self.stream.count);
        self.stream.message = Some(id.clone());
        let prompts = self.turn.as_ref().map(Turn::ids).unwrap_or_default();
        let (model, effort) = (self.settings.model.clone(), self.settings.effort.clone());
        out.events.push(ChatEvent::StreamStart { message_id: id.clone(), model, effort, prompts, settles_each: false });
        id
    }

    fn close_block(&mut self, out: &mut Output) {
        if let (Some((index, _)), Some(message_id)) = (self.stream.block.take(), self.stream.message.clone()) {
            out.events.push(ChatEvent::BlockStop { message_id, index });
        }
    }

    /// The text or thinking block deltas go to, opened when the kind changes.
    fn open_block(&mut self, out: &mut Output, block: BlockKind, now_ms: i64) -> u32 {
        let message_id = self.ensure_message(out);
        if let Some((index, open)) = self.stream.block
            && open == block
        {
            return index;
        }
        self.close_block(out);
        let index = self.stream.next_index;
        self.stream.next_index += 1;
        self.stream.block = Some((index, block));
        out.events.push(ChatEvent::BlockStart { message_id, index, block, tool_name: None, tool_id: None });
        let label = self.label();
        self.activity(out, label, now_ms);
        index
    }

    fn start_tool(&mut self, out: &mut Output, id: &str, update: &Value, now_ms: i64) {
        let message_id = self.ensure_message(out);
        self.close_block(out);
        let name = str_at(update, "name").or_else(|| str_at(update, "title")).or_else(|| str_at(update, "kind")).unwrap_or("tool");
        let index = self.stream.next_index;
        self.stream.next_index += 1;
        self.stream.tools.insert(id.to_string());
        out.events.push(ChatEvent::BlockStart {
            message_id: message_id.clone(),
            index,
            block: BlockKind::ToolUse,
            tool_name: Some(name.to_string()),
            tool_id: Some(id.to_string()),
        });
        // ACP may leave `rawInput` to a later update, and a block takes no input once it stops.
        self.stream.unstopped.push((id.to_string(), message_id, index));
        if let Some(input) = raw_input(update) {
            self.stop_tool(out, id, Some(input));
        }
        let label = format!("tool:{name}");
        self.activity(out, Some(&label), now_ms);
    }

    /// Streams a still-open tool block's input, when there is any, as its one delta and stops it.
    fn stop_tool(&mut self, out: &mut Output, id: &str, input: Option<&Value>) {
        let Some(at) = self.stream.unstopped.iter().position(|(open, ..)| open == id) else { return };
        let (_, message_id, index) = self.stream.unstopped.remove(at);
        if let Some(input) = input {
            out.events.push(ChatEvent::Delta { message_id: message_id.clone(), index, text: input.to_string() });
        }
        out.events.push(ChatEvent::BlockStop { message_id, index });
    }

    pub(super) fn end_message(&mut self, out: &mut Output) {
        self.close_block(out);
        for (_, message_id, index) in std::mem::take(&mut self.stream.unstopped) {
            out.events.push(ChatEvent::BlockStop { message_id, index });
        }
        self.stream.message = None;
        self.stream.next_index = 0;
    }

    /// A `session/prompt` replied. Only the last one in flight ends the turn: a steered-over prompt replies
    /// `end_turn` at once while the turn goes on under the newer one. A steer agy refused (a card waits) never joined it.
    pub(super) fn prompt_replied(&mut self, out: &mut Output, id: u64, outcome: Result<Value, rpc::RpcError>) {
        self.in_flight.retain(|i| *i != id);
        self.continuation.step(AgyWire::PromptReplied);
        if let (Err(err), Some(turn)) = (&outcome, self.turn.as_mut())
            && let Some(at) = turn.prompts.iter().skip(1).position(|(rpc, _)| *rpc == id)
            && !self.in_flight.is_empty()
        {
            let (_, prompt) = turn.prompts.remove(at + 1);
            out.events.push(refused("steer", err));
            out.events.push(stage(prompt, PromptStage::Cancelled));
            return;
        }
        if !self.in_flight.is_empty() {
            return;
        }
        self.end_message(out);
        let turn = self.turn.take().unwrap_or_default();
        let prompts = turn.ids();
        // agy withdrew the turn's own cards with its prompt; a detached card still holds background work.
        let (detached, withdrawn) = std::mem::take(&mut self.asks).into_iter().partition(|a| a.card.detached);
        self.asks = detached;
        for ask in withdrawn {
            out.events.push(ChatEvent::RequestCancelled { request: ask.card.id });
        }
        let reason = outcome.as_ref().ok().and_then(|r| str_at(r, "stopReason")).unwrap_or("end_turn").to_string();
        let (ok, interrupted) = match (&outcome, reason.as_str()) {
            (Err(err), _) => {
                out.events.push(failure("server_error", err.to_string(), prompts.clone(), None));
                (false, false)
            }
            (Ok(_), "cancelled") => (true, true),
            // agy maps only QUOTA_EXHAUSTED to `refusal`.
            (Ok(_), "refusal") => {
                out.events.push(failure(
                    TurnFailure::QUOTA_EXHAUSTED,
                    "agy refused the turn: the model's quota is exhausted".into(),
                    prompts.clone(),
                    Some(&reason),
                ));
                (false, false)
            }
            (Ok(_), "max_tokens" | "max_turn_requests") => {
                out.events.push(failure("max_tokens", format!("the turn stopped: {reason}"), prompts.clone(), Some(&reason)));
                (false, false)
            }
            (Ok(_), _) => (true, false),
        };
        let text = (!turn.text.is_empty()).then_some(turn.text);
        out.events.push(ChatEvent::TurnEnded { ok, interrupted, local: false, text });
        let settled = if interrupted { PromptStage::Cancelled } else { PromptStage::Completed };
        out.events.extend(prompts.into_iter().map(|p| stage(p, settled)));
        out.events.push(ChatEvent::Run { run: RunState::Idle });
        self.activity(out, None, 0);
        // A surviving ask needs Stop to reach the driver even with no prompt in flight.
        if !self.asks.is_empty() {
            out.events.extend(self.continuation.step(AgyWire::Work));
        }
    }

    /// `availableModels`, one choice per model: agy lists an id per thinking level (`gemini-4-neon-high`).
    pub(super) fn models(&mut self, models: &Value) {
        let list = models.get("availableModels").and_then(Value::as_array).cloned().unwrap_or_default();
        let listed = list.iter().filter_map(|m| {
            let id = str_at(m, "modelId")?.to_string();
            let description = str_at(m, "description").map(str::to_string);
            let label = str_at(m, "name").unwrap_or(&id).to_string();
            Some(ModelChoice {
                label,
                id,
                efforts: Vec::new(),
                description,
                resolved: None,
                default_effort: None,
                fast_description: None,
                default_fast: None,
            })
        });
        self.info.models = collapse_levels(listed.collect());
    }

    /// `configOptions` (in `session/new`, `config_option_update` and `set_config_option` replies): the base model, its
    /// thinking level and the mode. A model without levels lists no `thought_level`, so its effort is none.
    pub(super) fn config_options(&mut self, out: &mut Output, holder: &Value) {
        let Some(options) = holder.get("configOptions").and_then(Value::as_array) else { return };
        let current =
            |id: &str| options.iter().find(|o| str_at(o, "id") == Some(id)).and_then(|o| str_at(o, "currentValue")).map(str::to_string);
        let before = self.settings.clone();
        let effort = match current("model") {
            Some(_) => current("thought_level"),
            None => current("thought_level").or(before.effort),
        };
        let applied = Applied {
            model: current("model").or(before.model),
            effort,
            mode: current("mode").or(before.mode),
            ultracode: None,
            fast: None,
        };
        self.set(out, applied);
    }
}
