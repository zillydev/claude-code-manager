//! Prompt and tool images in one rollout. Only an open transcript asks the reader to collect these.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use serde_json::Value;

use super::{content, results, secret};
use crate::image_file::{image_from_data_url, read_image_file};
use crate::session::render::RenderedImage;

#[derive(Default)]
pub(super) struct Previews {
    pub by_id: HashMap<String, Vec<RenderedImage>>,
    pub prompts: HashMap<String, Vec<RenderedImage>>,
    wrappers: HashSet<String>,
    batch: Option<Vec<String>>,
}

impl Previews {
    pub fn observe(&mut self, kind: &str, p: &Value, input: Option<&Value>, prior: Option<(&[u8], u64)>) {
        let call = p["call_id"].as_str().unwrap_or_default();
        match (kind, p["type"].as_str().unwrap_or_default()) {
            ("event_msg", "task_started" | "task_complete" | "turn_aborted") => {
                self.wrappers.clear();
                self.batch = None;
            }
            ("response_item", "custom_tool_call" | "function_call")
                if matches!(p["name"].as_str(), Some("exec" | "wait")) =>
            {
                // Nested calls have item ids, but the response names only the wrapper. Overlap is ambiguous.
                self.batch = (self.wrappers.is_empty() && !call.is_empty()).then(Vec::new);
                self.wrappers.insert(call.to_owned());
            }
            ("event_msg", "item_completed") => {
                let item = &p["item"];
                let Some(id) = item["id"].as_str() else {
                    return;
                };
                match item["type"].as_str() {
                    Some("UserMessage") => {
                        let images = prompt_images(p, prior);
                        if !images.is_empty() {
                            self.prompts.insert(id.to_owned(), images);
                        }
                    }
                    Some("ImageView") => {
                        if let Some(batch) = &mut self.batch {
                            batch.push(id.to_owned());
                        }
                    }
                    Some("ImageGeneration") => {
                        let mut images = results::images(item);
                        if images.is_empty() {
                            if let Some(path) = item["saved_path"].as_str().filter(|p| !p.is_empty()) {
                                if let Ok(img) = read_image_file(&super::file_path(path)) {
                                    images.push(img);
                                }
                            }
                        }
                        if !images.is_empty() {
                            self.by_id.insert(id.to_owned(), images);
                        }
                    }
                    Some("McpToolCall") => {
                        let images = results::images(item);
                        if !images.is_empty() {
                            self.by_id.insert(id.to_owned(), images);
                            self.batch = None;
                        }
                    }
                    _ => {}
                }
            }
            ("response_item", "custom_tool_call_output" | "function_call_output")
                if self.wrappers.remove(call) =>
            {
                let Some(ids) = self.batch.take().filter(|b| !b.is_empty()) else {
                    return;
                };
                let recorded = p["output"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|o| o["type"] == "input_image")
                    .count();
                if ids.len() != recorded {
                    return;
                }
                let images = results::images(p);
                if images.len() == recorded {
                    self.by_id.extend(
                        ids.into_iter()
                            .zip(images.into_iter().map(|image| vec![image])),
                    );
                }
            }
            ("response_item", "custom_tool_call_output" | "function_call_output")
                if input.is_some_and(|args| !secret::has_secret(args)) =>
            {
                let images = results::images(p);
                if !images.is_empty() {
                    self.by_id.entry(call.to_owned()).or_insert(images);
                }
            }
            _ => {}
        }
    }
}

fn prompt_images(event: &Value, prior: Option<(&[u8], u64)>) -> Vec<RenderedImage> {
    let parts: Vec<_> = content::image_parts(event["item"].get("content")).collect();
    // Codex pairs a local path with the pixels sent to the model. The clipboard file can disappear or change.
    let recorded = prior.filter(|_| parts.iter().any(|p| p["type"] == "local_image"))
        .and_then(|(bytes, ordinal)| recorded_urls(bytes, ordinal, event))
        .unwrap_or_default();
    let paired = recorded.len() == parts.len();
    parts.into_iter().enumerate().filter_map(|(i, part)| {
        if part["type"] != "local_image" {
            return results::image_url(part);
        }
        if recorded.is_empty() {
            return read_image_file(part["path"].as_str()?).ok();
        }
        // Ambiguous or invalid recordings cannot be replaced by the file currently at that path.
        paired.then(|| recorded[i].as_ref()).and_then(image_from_data_url)
    }).collect()
}

// Borrow image URLs from the rollout so even an oversized recording needs no second payload buffer.
#[derive(Deserialize)]
struct RawLine<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    ordinal: u64,
    #[serde(default)]
    metadata: Value,
    #[serde(borrow)]
    payload: RawMessage<'a>,
}

#[derive(Deserialize)]
struct RawMessage<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    role: &'a str,
    id: Option<&'a str>,
    turn_id: Option<&'a str>,
    #[serde(default, rename = "internal_chat_message_metadata_passthrough")]
    meta: Value,
    #[serde(borrow)]
    content: Vec<RawPart<'a>>,
}

#[derive(Deserialize)]
struct RawPart<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(borrow, default)]
    text: Cow<'a, str>,
    #[serde(borrow, default, alias = "imageUrl")]
    image_url: Cow<'a, str>,
}

fn recorded_urls<'a>(bytes: &'a [u8], ordinal: u64, event: &Value) -> Option<Vec<Cow<'a, str>>> {
    let line: RawLine<'_> = serde_json::from_slice(bytes).ok()?;
    let p = line.payload;
    if line.kind != "response_item" || line.ordinal != ordinal || p.kind != "message" || p.role != "user" {
        return None;
    }
    let retained = &line.metadata["retained_source"]["id"];
    let turn = event["turn_id"].as_str()?;
    let turns = [p.turn_id, retained["turn_id"].as_str(), p.meta["turn_id"].as_str()];
    if turns.into_iter().flatten().any(|id| id != turn)
        || retained["role"].as_str().is_some_and(|role| role != "user")
        || retained["message_id"].as_str().is_some_and(|id| Some(id) != p.id)
        || !user_content(&p.meta, &p.content)
    {
        return None;
    }
    let text = event["item"]["content"].as_array()?.iter().filter(|p| p["type"] == "text").filter_map(|p| p["text"].as_str());
    // Only the raw record wraps each local image in opening and closing input_text parts.
    let raw = p.content.iter().enumerate().filter_map(|(i, part)| {
        let s = part.text.as_ref();
        let opens = (s == "<image>" || s.starts_with("<image name=")) && p.content.get(i + 1).is_some_and(|c| c.kind == "input_image");
        let closes = s == "</image>" && i > 0 && p.content[i - 1].kind == "input_image";
        (part.kind == "input_text" && !opens && !closes).then_some(s)
    });
    if !raw.eq(text) {
        return None;
    }
    Some(p.content.into_iter().filter(|c| c.kind == "input_image").map(|c| c.image_url).collect())
}

// Injected context can also have the user role. Older rollouts omit per-part provenance.
fn user_content(meta: &Value, content: &[RawPart<'_>]) -> bool {
    if let Some(items) = meta["content_item_metadata"].as_array() {
        if items.len() != content.len() || items.iter().any(|m| m["provenance"]["type"] != "user") {
            return false;
        }
    }
    if let Some(kinds) = meta["content_item_kinds"].as_array() {
        let expected = content.iter().map(|c| if c.kind == "input_image" { "user.image" } else { "user.text" });
        return kinds.iter().eq(expected);
    }
    true
}
