//! The stream-json lines ccm writes, and the argv, pure. Shapes follow `@anthropic-ai/claude-agent-sdk`'s `sdk.d.ts`
//! at 2.1.332, as the recordings in `tests/fixtures/claude-wire/` hold them.

/// The levels Claude takes: never Codex's `ultra`.
pub use ccm_domain::backend::chat::CLAUDE_EFFORTS as EFFORTS;
use ccm_domain::backend::chat::{ImageAttachment, PromptId};
use serde_json::{Value, json};

/// How long after Claude takes a prompt into a running turn a Stop still puts it back in the queue.
pub const REQUEUE_MS: u64 = 10_000;

/// Print mode speaking stream-json both ways, which every run ccm starts uses.
const STREAM: [&str; 6] = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"];

/// The args of a run that only answers control requests (`initialize`, a title) and writes no session file.
pub fn hostless_args() -> Vec<String> {
    STREAM.iter().chain(&["--no-session-persistence"]).map(|s| s.to_string()).collect()
}

/// The args after the program: `resume` reopens the session's file (`--resume`), else it starts (`--session-id`);
/// a model or effort that could read as a flag is left out, and `ultracode`, on or off, goes in the flag settings (which
/// outrank the user's own).
pub fn args(session: &str, resume: bool, model: Option<&str>, effort: Option<&str>, ultracode: Option<bool>) -> Vec<String> {
    let mut args: Vec<String> = STREAM
        .iter()
        .chain(&[
            "--include-partial-messages",
            "--replay-user-messages",
            "--permission-prompt-tool",
            "stdio",
            "--dangerously-skip-permissions",
        ])
        .map(|s| s.to_string())
        .collect();
    args.push(if resume { "--resume" } else { "--session-id" }.to_string());
    args.push(session.to_string());
    if let Some(model) = model.filter(|m| safe_model(m)) {
        args.extend(["--model".to_string(), model.to_string()]);
    }
    if let Some(effort) = effort.filter(|e| safe_effort(e)) {
        args.extend(["--effort".to_string(), effort.to_string()]);
    }
    if let Some(on) = ultracode {
        args.extend(["--settings".to_string(), json!({ "ultracode": on }).to_string()]);
    }
    args
}

/// A model id fit for a command line: letters, digits, `.`, `-`, `_`, `[`, `]`, not led by `-`.
pub fn safe_model(model: &str) -> bool {
    !model.is_empty()
        && !model.starts_with('-')
        && model.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '[' | ']'))
}

/// One of `EFFORTS`, which `--effort` and `effortLevel` take.
pub fn safe_effort(effort: &str) -> bool {
    EFFORTS.contains(&effort)
}

/// Any control request ccm writes.
pub fn request(request_id: &str, request: Value) -> String {
    json!({ "type": "control_request", "request_id": request_id, "request": request }).to_string()
}

/// `initialize`, first of all: with `perTaskStopAffordance` an interrupt spares background subagents.
pub fn initialize(request_id: &str) -> String {
    request(request_id, json!({ "subtype": "initialize", "perTaskStopAffordance": true }))
}

/// The model, effort and settings that answer next (`applied`) and the merged settings (`effective`).
pub fn get_settings(request_id: &str) -> String {
    request(request_id, json!({ "subtype": "get_settings" }))
}

/// The account's plan and limits (`rate_limits`), with no model turn.
pub fn get_usage(request_id: &str) -> String {
    request(request_id, json!({ "subtype": "get_usage" }))
}

/// Thinking streams as summaries instead of empty deltas; with no `max_thinking_tokens` the budget stays as it is.
pub fn thinking_summaries(request_id: &str) -> String {
    request(request_id, json!({ "subtype": "set_max_thinking_tokens", "thinking_display": "summarized" }))
}

/// Asks Claude to name a conversation from `description`; answered `{title}`, null for a description under 10
/// characters. With `persist` the name is written as the session's `ai-title` line, and a rename or an earlier title
/// comes back as it stands; without it a fresh title is only answered, and no session need run.
pub fn generate_session_title(request_id: &str, description: &str, persist: bool) -> String {
    request(request_id, json!({ "subtype": "generate_session_title", "description": description, "persist": persist }))
}

/// `None` is the plan's default model.
pub fn set_model(request_id: &str, model: Option<&str>) -> String {
    request(request_id, json!({ "subtype": "set_model", "model": model }))
}

/// Only `effortLevel` goes in the flag overlay, which could also carry permission rules and hooks; `None` clears it.
pub fn set_effort(request_id: &str, effort: Option<&str>) -> String {
    request(request_id, json!({ "subtype": "apply_flag_settings", "settings": { "effortLevel": effort } }))
}

/// Ultracode on or off for the session, the effort kept. An `effortLevel` that moves the level turns it off, so a
/// toggle kept across an effort change is sent again after it.
pub fn set_ultracode(request_id: &str, on: bool) -> String {
    request(request_id, json!({ "subtype": "apply_flag_settings", "settings": { "ultracode": on } }))
}

/// Stops one background task. Claude answers `{}` even for an id it never knew: only its leaving
/// `background_tasks_changed` says it stopped.
pub fn stop_task(request_id: &str, task: &str) -> String {
    request(request_id, json!({ "subtype": "stop_task", "task_id": task }))
}

pub fn set_mode(request_id: &str, mode: &str) -> String {
    request(request_id, json!({ "subtype": "set_permission_mode", "mode": mode }))
}

/// A Stop naming the turn it means (`for_user_message_uuids`, each of `for_prompts`, which the queue machine caps at
/// `ccm_domain::machines::queue::STOP_NAMES`): one naming none of the running turn's prompts is spared. With no prompts
/// it is bare and stops whatever runs. `cancel_queued` also cancels every prompt still queued (each answers a
/// `cancelled` lifecycle) instead of starting them once the turn stops.
pub fn interrupt(request_id: &str, for_prompts: &[PromptId], cancel_queued: bool) -> String {
    let mut body = json!({ "subtype": "interrupt" });
    if !for_prompts.is_empty() {
        let names: Vec<&str> = for_prompts.iter().map(|p| p.0.as_str()).collect();
        body["for_user_message_uuids"] = json!(names);
    }
    if cancel_queued {
        body["cancel_queued"] = json!(true);
    }
    request(request_id, body)
}

/// A prompt typed by a person; its uuid becomes the line's uuid in the session file. A `steer` into a running turn goes
/// back in the queue if a Stop crosses Claude taking it into that turn.
pub fn user(prompt: &PromptId, session: &str, text: &str, images: &[ImageAttachment], steer: bool) -> String {
    let content = if images.is_empty() {
        json!(text)
    } else {
        let mut blocks = vec![json!({ "type": "text", "text": text })];
        blocks.extend(
            images.iter().map(|i| json!({ "type": "image", "source": { "type": "base64", "media_type": i.media_type, "data": i.base64 } })),
        );
        Value::Array(blocks)
    };
    let mut line = json!({
        "type": "user",
        "uuid": prompt.0,
        "session_id": session,
        "parent_tool_use_id": null,
        "message": { "role": "user", "content": content },
        "origin": { "kind": "human" },
    });
    if steer {
        line["requeue_if_interrupted_within_ms"] = json!(REQUEUE_MS);
    }
    line.to_string()
}

/// Lets a call run; `updated` is its input, with a question's `answers` added.
pub fn allow(request_id: &str, updated: Value) -> String {
    respond(request_id, json!({ "behavior": "allow", "updatedInput": updated }))
}

/// Refuses a call; Claude hands `message` (the domain's deny text) to the model verbatim. With `interrupt` the turn ends
/// as a Stop over it.
pub fn deny(request_id: &str, message: &str, interrupt: bool) -> String {
    let mut body = json!({ "behavior": "deny", "message": message });
    if interrupt {
        body["interrupt"] = json!(true);
    }
    respond(request_id, body)
}

/// Declines an MCP server's `elicitation`, as the SDK does for a host with no `onElicitation`.
pub fn decline(request_id: &str) -> String {
    respond(request_id, json!({ "action": "decline" }))
}

/// Answers a request ccm cannot serve, so the turn does not wait on it forever.
pub fn error(request_id: &str, error: &str) -> String {
    json!({ "type": "control_response", "response": { "subtype": "error", "request_id": request_id, "error": error } }).to_string()
}

fn respond(request_id: &str, response: Value) -> String {
    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request_id, "response": response } }).to_string()
}
