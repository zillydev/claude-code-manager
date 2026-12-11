//! Image results in one rollout. Only an open transcript asks the reader to collect these.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{results, secret};
use crate::session::render::RenderedImage;

#[derive(Default)]
pub(super) struct Previews {
    pub by_id: HashMap<String, Vec<RenderedImage>>,
    wrappers: HashSet<String>,
    batch: Option<Vec<String>>,
}

impl Previews {
    pub fn observe(&mut self, kind: &str, p: &Value, input: Option<&Value>) {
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
                    Some("ImageView") => {
                        if let Some(batch) = &mut self.batch {
                            batch.push(id.to_owned());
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
