//! A reading in a few words a turn, for the tests to compare whole.

use crate::session::render::{RenderedBlock, RenderedTurn};
use crate::store::opencode::Reading;

fn quoted(text: &str) -> String {
    let short: String = text.chars().take(60).collect();
    format!("{:?}{}", short, if short.len() < text.len() { "…" } else { "" })
}

fn block(b: &RenderedBlock) -> String {
    match b {
        RenderedBlock::Text { text } => quoted(text),
        RenderedBlock::ThinkingSummary { text } => format!("thinks {}", quoted(text)),
        RenderedBlock::ToolCall { name, input_summary, result, .. } => {
            let result = result.as_ref().map_or("running".to_owned(), |r| {
                let images = if r.images.is_empty() { String::new() } else { format!(" + {} image", r.images.len()) };
                let files = r.file_changes.iter().flat_map(|c| &c.files);
                let files: String = files.map(|f| format!(" {}{}@{}", if f.created { "new " } else { "" }, f.path, f.hunks.len())).collect();
                format!("{} {}{images}{files}", if r.is_error { "failed" } else { "ok" }, quoted(&r.text))
            });
            format!("{name}({input_summary}) {result}")
        }
        other => format!("{other:?}"),
    }
}

pub(super) fn draw(r: &Reading) -> String {
    let turns = r.rendered.turns.iter().map(|t| match t {
        RenderedTurn::User { text, images, .. } => {
            format!("user {}{}", quoted(text), if images.is_empty() { String::new() } else { format!(" + {} image", images.len()) })
        }
        RenderedTurn::Assistant { model, effort, blocks, fork_uuid, .. } => {
            let effort = effort.as_ref().map(|e| format!(" {e}")).unwrap_or_default();
            let blocks: String = blocks.iter().map(|b| format!("\n  {}", block(b))).collect();
            let end = if fork_uuid.is_empty() { "" } else { "\n  ends" };
            format!("{}{effort}{blocks}{end}", model.as_deref().unwrap_or("no model"))
        }
        RenderedTurn::System { content, .. } => format!("system {}", quoted(content)),
        RenderedTurn::Command { command, output, .. } => format!("command {command}{}", output.as_ref().map(|o| format!(" -> {}", quoted(o))).unwrap_or_default()),
        RenderedTurn::Bash { command, stdout, stderr, .. } => {
            let failed = if stderr.is_empty() { String::new() } else { format!(" failed {}", quoted(stderr)) };
            format!("! {} -> {}{failed}", command.as_deref().unwrap_or_default(), quoted(stdout))
        }
        RenderedTurn::TaskNotification { status, summary, result, .. } => format!("task {status} {} {}", quoted(summary), quoted(result)),
        RenderedTurn::ApiError { text, .. } => format!("error {}", quoted(text)),
        RenderedTurn::Interrupted { .. } => "stopped".to_owned(),
        RenderedTurn::Compaction { messages_before } => format!("--- after {messages_before}"),
        RenderedTurn::Summary { content, .. } => format!("summary {}", quoted(content)),
        other => format!("{other:?}"),
    });
    turns.collect::<Vec<_>>().join("\n")
}
