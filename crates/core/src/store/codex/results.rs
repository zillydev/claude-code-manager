//! Result fields shared by app-server items and saved rollout items.

use base64::engine::general_purpose::STANDARD;
use base64::read::DecoderReader;
use std::collections::HashMap;
use serde_json::Value;

use super::read::CallInfo;
use crate::session::reader::{Part, Turn};
use crate::session::render::tool_tokens::{attribute_step, positive_diff, CallPayload};

/// Tracks completed calls and prose between consecutive Codex `token_usage_record` lines in one turn.
#[derive(Default)]
pub(super) struct StepUsage {
    last: Option<(String, u64)>,
    calls: Vec<(usize, usize, String)>,
    prose_bytes: usize,
}

impl StepUsage {
    pub(super) fn reset(&mut self) {
        self.calls.clear();
        self.prose_bytes = 0;
        self.last = None;
    }

    pub(super) fn push_call(&mut self, turn_idx: usize, part_idx: usize, id: String) {
        self.calls.push((turn_idx, part_idx, id));
    }

    pub(super) fn add_prose(&mut self, bytes: usize) {
        self.prose_bytes = self.prose_bytes.saturating_add(bytes);
    }

    pub(super) fn on_usage(&mut self, turn_id: String, input_tokens: u64, turns: &[Turn], info: &mut HashMap<String, CallInfo>) {
        if let Some((prev_turn, prev_in)) = &self.last {
            if prev_turn == &turn_id && !self.calls.is_empty() {
                if let Some(delta) = positive_diff(Some(*prev_in), Some(input_tokens)) {
                    let payloads: Vec<CallPayload> = self
                        .calls
                        .iter()
                        .map(|(ti, pi, _)| match turns.get(*ti).and_then(|t| t.parts.get(*pi)) {
                            Some(Part::Call(c)) => CallPayload {
                                has_result: c.result.is_some(),
                                input_bytes: c.input.to_string().len(),
                                result_bytes: c.result.as_ref().map_or(0, |r| r.text.len()),
                                images: c.result.as_ref().map_or(0, |r| r.images),
                            },
                            _ => CallPayload { has_result: false, input_bytes: 0, result_bytes: 0, images: 0 },
                        })
                        .collect();
                    for ((_, _, id), tokens) in self.calls.iter().zip(attribute_step(&payloads, self.prose_bytes, Some(delta))) {
                        if let Some(c) = info.get_mut(id) {
                            c.context_tokens = tokens;
                        }
                    }
                }
            }
        }
        self.calls.clear();
        self.prose_bytes = 0;
        self.last = Some((turn_id, input_tokens));
    }
}

use super::secret;
use crate::image_file::MAX_IMAGE_BYTES;
use crate::session::render::RenderedImage;

pub fn exit_code(item: &Value) -> Option<i64> {
    item.get("exitCode")
        .or_else(|| item.get("exit_code"))
        .and_then(Value::as_i64)
}

pub fn failed(item: &Value) -> bool {
    matches!(
        item["status"].as_str(),
        Some("failed" | "declined" | "cancelled" | "canceled")
    ) || exit_code(item).is_some_and(|n| n != 0)
        || !item["error"].is_null()
        || item["success"] == false
        || item["result"]["isError"] == true
        || item["result"]["is_error"] == true
}

pub fn text(item: &Value, streamed: &str) -> String {
    secret::redact(&item["arguments"], output(item, streamed))
}

fn output(item: &Value, streamed: &str) -> String {
    let error = item["error"]["message"]
        .as_str()
        .or_else(|| item["error"].as_str())
        .unwrap_or_default();
    let output = match item["type"].as_str().unwrap_or_default() {
        "CommandExecution" | "commandExecution" => item["aggregatedOutput"]
            .as_str()
            .or_else(|| item["aggregated_output"].as_str())
            .filter(|t| !t.is_empty())
            .unwrap_or(streamed)
            .to_owned(),
        "FileChange" | "fileChange" => [item["stdout"].as_str(), item["stderr"].as_str()]
            .into_iter()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        "Extension" | "webSearch" => search_results(item.get("results")),
        "mcpToolCall" | "McpToolCall" | "dynamicToolCall" => {
            let result = &item["result"];
            let text = content(item)
                .filter(|p| matches!(p["type"].as_str(), Some("text" | "inputText")))
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            result
                .get("structuredContent")
                .or_else(|| result.get("structured_content"))
                .filter(|v| text.is_empty() && !v.is_null())
                .map_or(text, Value::to_string)
        }
        "collabAgentToolCall" => item["agentsStates"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, agent)| agent["message"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    if !error.is_empty() && !output.contains(error) {
        return if output.is_empty() {
            error.to_owned()
        } else {
            format!("{output}\n{error}")
        };
    }
    output
}

/// Keep completion labels out of the command output exposed to CLI readers and queries.
pub fn display(text: String, failed: bool, exit_code: Option<i64>, has_images: bool) -> String {
    if !text.trim().is_empty() || has_images { return text; }
    if let Some(code) = exit_code { return format!("Exit code {code} · no output"); }
    if failed { "Tool failed · no output".to_owned() } else { "Completed · no output".to_owned() }
}

fn content(item: &Value) -> impl Iterator<Item = &Value> {
    item.pointer("/result/content")
        .or_else(|| item.get("contentItems"))
        .or_else(|| item.get("output"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

pub fn images(item: &Value) -> Vec<RenderedImage> {
    if secret::has_secret(&item["arguments"]) {
        return Vec::new();
    }
    content(item)
        .filter_map(|p| {
            match p["type"].as_str()? {
                "image" => inline_image(
                    p["mimeType"].as_str().or_else(|| p["mime_type"].as_str())?,
                    p["data"].as_str()?,
                ),
                "input_image" | "inputImage" => image_url(p),
                _ => None,
            }
        })
        .collect()
}

pub(super) fn image_url(part: &Value) -> Option<RenderedImage> {
    let url = part["image_url"].as_str().or_else(|| part["imageUrl"].as_str())?;
    data_url(url)
}

pub(super) fn data_url(url: &str) -> Option<RenderedImage> {
    let (media, data) = url.strip_prefix("data:")?.split_once(";base64,")?;
    inline_image(media, data)
}

fn inline_image(media: &str, data: &str) -> Option<RenderedImage> {
    if !media.starts_with("image/") || data.is_empty() || data.len() as u64 > MAX_IMAGE_BYTES.div_ceil(3) * 4 {
        return None;
    }
    // Validate the exact decoded size with fixed scratch space. The renderer consumes the original base64.
    let mut decoder = DecoderReader::new(data.as_bytes(), &STANDARD);
    let size = std::io::copy(&mut decoder, &mut std::io::sink()).ok()?;
    (size <= MAX_IMAGE_BYTES).then(|| RenderedImage { media_type: media.to_owned(), data: data.to_owned() })
}

fn search_results(results: Option<&Value>) -> String {
    let each = results
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|r| {
            let f = |k: &str| r.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
            let source = f("url").or_else(|| f("domain"));
            let body = f("snippet").or_else(|| f("text")).or_else(|| r.as_str());
            [f("title"), source, body]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("\n")
        });
    each.filter(|b| !b.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}
