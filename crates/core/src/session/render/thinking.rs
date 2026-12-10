//! A thinking block as the transcript draws it: real thinking, or the kind of summary Claude Code wrote in its place.

use super::RenderedBlock;

/// Claude Code persists real thinking as an empty string, so any text is a
/// summary; the signature's protobuf header names which kind of summary.
pub(super) fn render_thinking(thinking: &str, signature: Option<&str>) -> RenderedBlock {
    let text = thinking.trim();
    if text.is_empty() {
        return RenderedBlock::Thinking { thinking: thinking.to_string() };
    }
    let text = text.to_string();
    if signature_kind_is_thinking(signature) {
        RenderedBlock::ThinkingSummary { text }
    } else {
        RenderedBlock::Narration { text }
    }
}

fn signature_kind_is_thinking(signature: Option<&str>) -> bool {
    use base64::Engine as _;
    let Some(sig) = signature else { return false };
    // The kind sits in the first few dozen bytes; decode a 4-aligned prefix.
    let head = &sig[..sig.len().min(64) & !3];
    base64::engine::general_purpose::STANDARD
        .decode(head)
        .is_ok_and(|bytes| bytes.windows(8).any(|w| w == b"thinking"))
}
