//! A model vendor for a real OpenCode in tests: an OpenAI-compatible server on loopback that says what the prompt tells it
//! to, so that a turn needs no account and goes the same way each time.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, TcpListener};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::http::{Asked, Server};

/// A script in a prompt. OpenCode passes the prompt on as it is.
pub(super) const SCRIPT: &str = "@@([A-Za-z0-9+/=]+)@@";
static SCRIPTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(SCRIPT).unwrap());

/// What it answers a request for a title with, and one for a summary, which OpenCode takes only under a heading of its own.
pub const TITLE: &str = "Stub title";
pub const SUMMARY: &str = "## Objective\n- Stub summary.\n";

/// One thing an answer does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Say {
    Text(String),
    Reason(String),
    /// `part0 part1 …`, this long after one another.
    Slow { parts: usize, gap_ms: u64 },
    /// A call of the tool `name`.
    Call { name: String, input: Value },
    /// The whole answer: an error of the vendor's.
    Refuse { status: u16, message: String },
    /// The connection ends in the middle of the answer.
    Cut,
}

impl Say {
    pub fn text(text: &str) -> Say {
        Say::Text(text.to_owned())
    }

    pub fn call(name: &str, input: Value) -> Say {
        Say::Call { name: name.to_owned(), input }
    }
}

#[derive(Serialize, Deserialize)]
struct Script {
    /// Two prompts of one script are still two.
    id: Uuid,
    answers: Vec<Vec<Say>>,
}

/// What a prompt's text ends in to have the model give `answers`, one to each request, and `done` to any more. The newest
/// prompt that has a script is the one it goes by.
pub fn script(answers: &[&[Say]]) -> String {
    let script = Script { id: Uuid::new_v4(), answers: answers.iter().map(|answer| answer.to_vec()).collect() };
    format!(" @@{}@@", STANDARD.encode(json!(script).to_string()))
}

pub struct ScriptedModel {
    url: String,
    asked: Arc<Mutex<Vec<Value>>>,
    _server: Server,
}

impl ScriptedModel {
    pub fn start() -> io::Result<ScriptedModel> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let url = format!("http://{}/v1", listener.local_addr()?);
        let all: Arc<Mutex<Vec<Value>>> = Arc::default();
        let (asked, given) = (Arc::clone(&all), Mutex::new(HashMap::new()));
        let server = Server::start(listener, move |request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
            let answer = answer(&body, &given);
            asked.lock().unwrap_or_else(PoisonError::into_inner).push(body);
            // OpenCode hangs up on an answer it was told to stop.
            say(request, &answer).ok();
        })?;
        Ok(ScriptedModel { url, asked: all, _server: server })
    }

    /// The `opencode.json` of a home whose one vendor is this, `stub`, with the models `m`, which runs by default and has
    /// two efforts, `wide` with others, and `plain` with none.
    pub fn config(&self) -> Value {
        let model = |name: &str, context: u64, efforts: &[&str]| {
            let efforts = efforts.iter().map(|effort| json!({ "id": effort, "settings": { "reasoningEffort": effort } }));
            json!({
                "name": name, "capabilities": { "tools": true, "input": ["text", "image"], "output": ["text"] },
                "limit": { "context": context, "output": 1000 }, "variants": efforts.collect::<Vec<_>>(),
            })
        };
        let models = json!({ "m": model("M", 100_000, &["low", "high"]), "wide": model("Wide", 200_000, &["high", "max"]), "plain": model("Plain", 100_000, &[]) });
        let settings = json!({ "baseURL": self.url, "apiKey": "none" });
        json!({ "model": "stub/m", "providers": { "stub": { "name": "Stub", "package": "@ai-sdk/openai-compatible", "settings": settings, "models": models } } })
    }

    /// Every request so far, as OpenCode wrote it.
    pub fn asked(&self) -> Vec<Value> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// What the newest script asks for next; `given` counts the answers each gave.
fn answer(body: &Value, given: &Mutex<HashMap<Uuid, usize>>) -> Vec<Say> {
    let messages: Vec<(&str, String)> = body["messages"].as_array().into_iter().flatten().map(|m| (m["role"].as_str().unwrap_or_default(), text(m))).collect();
    let last = messages.last().map_or("", |(_, text)| text.as_str());
    let lower = |text: &str| text.chars().take(4000).collect::<String>().to_lowercase();
    if body["tools"].as_array().is_none_or(Vec::is_empty) {
        let title = messages.first().is_some_and(|(_, first)| lower(first).contains("title")) || lower(last).contains("title");
        return vec![Say::text(if title { TITLE } else { SUMMARY })];
    }
    // A summary is asked for with the tools of the turn before it, and in a message of its own.
    if !SCRIPTED.is_match(last) && ["summar", "compact", "checkpoint"].iter().any(|word| lower(last).contains(word)) {
        return vec![Say::text(SUMMARY)];
    }
    let scripts = messages.iter().rev().filter(|(role, _)| *role == "user").find_map(|(_, text)| SCRIPTED.captures_iter(text).last());
    let script = scripts.and_then(|found| serde_json::from_slice::<Script>(&STANDARD.decode(&found[1]).ok()?).ok());
    let next = script.and_then(|script| {
        let mut given = given.lock().unwrap_or_else(PoisonError::into_inner);
        let count = given.entry(script.id).or_default();
        *count += 1;
        script.answers.get(*count - 1).cloned()
    });
    next.unwrap_or_else(|| vec![Say::text("done")])
}

/// A message's text, whole or in parts.
fn text(message: &Value) -> String {
    let content = &message["content"];
    let parts = content.as_array().into_iter().flatten().filter_map(|part| part["text"].as_str());
    content.as_str().map_or_else(|| parts.collect(), str::to_owned)
}

fn say(request: Asked, answer: &[Say]) -> io::Result<()> {
    if let [Say::Refuse { status, message }] = answer {
        request.answer_json(*status, &json!({ "error": { "message": message, "type": "refused", "code": null } }));
        return Ok(());
    }
    let events = request.stream()?;
    let send = |delta: Value, finish: Option<&str>, more: Value| {
        let mut chunk = json!({ "id": "c", "object": "chat.completion.chunk", "created": 1, "model": "m", "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }] });
        if !more.is_null() {
            chunk["usage"] = more;
        }
        events.send(&chunk.to_string())
    };
    let mut calls = 0;
    for part in answer {
        match part {
            Say::Text(text) => send(json!({ "role": "assistant", "content": text }), None, Value::Null)?,
            Say::Reason(text) => send(json!({ "role": "assistant", "reasoning_content": text }), None, Value::Null)?,
            Say::Slow { parts, gap_ms } => {
                for n in 0..*parts {
                    send(json!({ "role": "assistant", "content": format!("part{n} ") }), None, Value::Null)?;
                    thread::sleep(Duration::from_millis(*gap_ms));
                }
            }
            Say::Call { name, input } => {
                let function = json!({ "name": name, "arguments": input.to_string() });
                let call = json!({ "index": calls, "id": format!("call_{}", Uuid::new_v4().simple()), "type": "function", "function": function });
                send(json!({ "role": "assistant", "tool_calls": [call] }), None, Value::Null)?;
                calls += 1;
            }
            Say::Refuse { .. } | Say::Cut => return Ok(()),
        }
    }
    let usage = json!({ "prompt_tokens": 100, "completion_tokens": 5, "total_tokens": 105 });
    send(json!({}), Some(if calls > 0 { "tool_calls" } else { "stop" }), usage)?;
    events.send("[DONE]")?;
    events.end()
}

#[cfg(test)]
mod tests;
