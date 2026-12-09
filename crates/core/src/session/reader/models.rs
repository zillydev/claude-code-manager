//! What `info` says about the models a document ran: each with the reasoning efforts it ran at, most used first.

use serde_json::{json, Map, Value};

use super::Doc;

/// `info`'s `models` line, empty when no model is named: `claude-opus-5-5 (medium, high effort) · claude-opus-5`.
pub fn line(doc: &Doc) -> String {
    if doc.models.is_empty() {
        return String::new();
    }
    let models: Vec<String> = doc
        .models
        .iter()
        .map(|m| match doc.efforts.iter().find(|(x, _)| x == m) {
            Some((_, efforts)) => format!("{m} ({} effort)", efforts.join(", ")),
            None => m.clone(),
        })
        .collect();
    format!("models   {}\n", models.join(" · "))
}

/// `info --json`'s `efforts`: each model's efforts by its name, leaving out a model that recorded none.
pub fn efforts_json(doc: &Doc) -> Value {
    Value::Object(doc.efforts.iter().map(|(m, e)| (m.clone(), json!(e))).collect::<Map<_, _>>())
}
