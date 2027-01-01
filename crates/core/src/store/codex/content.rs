//! What the `content` of a rollout's messages holds: text and images.

use serde_json::Value;

use crate::session::reader::Part;

/// The `type: kind` parts' text, joined.
pub(super) fn texts(content: Option<&Value>, kind: &str) -> String {
    let parts = content.and_then(Value::as_array).into_iter().flatten();
    let text: Vec<&str> = parts.filter(|c| c.get("type").and_then(Value::as_str) == Some(kind)).filter_map(|c| c.get("text")?.as_str()).collect();
    text.join("")
}

pub(super) fn image_parts(content: Option<&Value>) -> impl Iterator<Item = &Value> {
    content.and_then(Value::as_array).into_iter().flatten()
        .filter(|part| matches!(part["type"].as_str(), Some("local_image" | "image" | "input_image")))
}

/// A prompt's text, then a part per image it attached.
pub(super) fn user_parts(content: Option<&Value>) -> Vec<Part> {
    let all = content.and_then(Value::as_array).into_iter().flatten();
    let text: Vec<_> = all.filter(|p| p["type"] == "text").filter_map(|p| p["text"].as_str()).collect();
    std::iter::once(Part::Text(text.join("\n"))).chain(image_parts(content).map(|_| Part::Image)).collect()
}
