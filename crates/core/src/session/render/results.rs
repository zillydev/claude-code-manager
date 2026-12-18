//! Tool-result extraction from user events, shared by full renders and incremental live-tail back-fills.

use std::collections::HashMap;

use serde::Serialize;

use super::{RenderedImage, ToolCallResult};
use crate::session::event::{Event, MessageContent, ToolResultBlock, ToolResultContent, UserBlock};
use crate::session::file_changes::{self, FileChanges};

pub(super) struct ToolResultEntry {
    pub text: String,
    pub is_error: bool,
    pub images: Vec<RenderedImage>,
    pub file_changes: Option<FileChanges>,
}

impl ToolResultEntry {
    pub(super) fn to_call_result(&self) -> ToolCallResult {
        ToolCallResult {
            text: self.text.clone(),
            is_error: self.is_error,
            images: self.images.clone(),
            file_changes: self.file_changes.clone().map(Box::new),
        }
    }
}

/// A tool_result observed in a batch of events, used by the live tail to back-fill an earlier call.
#[derive(Debug, Clone, Serialize)]
pub struct ToolResultUpdate {
    pub tool_use_id: String,
    pub text: String,
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<RenderedImage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_changes: Option<FileChanges>,
}

/// Extract every tool_result in `events` (a tail batch), keyed for back-fill.
pub fn tool_result_updates(events: &[Event]) -> Vec<ToolResultUpdate> {
    let refs: Vec<&Event> = events.iter().collect();
    collect_tool_results(&refs)
        .into_iter()
        .map(|(id, e)| ToolResultUpdate {
            tool_use_id: id,
            text: e.text,
            is_error: e.is_error,
            images: e.images,
            file_changes: e.file_changes,
        })
        .collect()
}

pub(super) fn collect_tool_results(path: &[&Event]) -> HashMap<String, ToolResultEntry> {
    let mut out = HashMap::new();
    for ev in path {
        let Event::User(u) = ev else { continue };
        let MessageContent::Blocks(blocks) = &u.message.content else { continue };
        // `toolUseResult` belongs to the line, so it's only attributable when the line holds one result.
        let results_on_line = blocks.iter().filter(|b| matches!(b, UserBlock::ToolResult { .. })).count();
        for b in blocks {
            let UserBlock::ToolResult { tool_use_id, content, is_error } = b else { continue };
            let images = match content {
                ToolResultContent::Blocks(bs) => bs
                    .iter()
                    .filter_map(|b| match b {
                        ToolResultBlock::Image { source } => RenderedImage::from_source(source),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            out.insert(
                tool_use_id.clone(),
                ToolResultEntry {
                    text: content.as_text(),
                    is_error: *is_error,
                    images,
                    file_changes: (results_on_line == 1)
                        .then(|| file_changes::from_tool_use_result(u.tool_use_result.as_ref()))
                        .flatten(),
                },
            );
        }
    }
    out
}
