//! Answers to questions a call asked `isSecret`. Codex writes a `request_user_input` answer in clear in the call's
//! output, `{"answers":{"<question id>":{"answers":[…]}}}`, so the output is read with each secret answer replaced.
//! Which questions are secret comes from the paired call's own `questions`, whatever the tool's name or namespace.

use serde_json::{json, Value};

/// What a secret answer reads as, and the whole output when the secret ones cannot be told apart.
pub const REDACTED: &str = "[redacted]";

/// `output` with the answer to each of `input`'s secret questions redacted; all of it when it is not the answer map
/// those questions can be found in.
pub(super) fn redact(input: &Value, output: String) -> String {
    let questions = input.get("questions").and_then(Value::as_array).into_iter().flatten();
    let secret: Vec<Option<&str>> = questions.filter(|q| is_secret(q)).map(|q| q.get("id").and_then(Value::as_str)).collect();
    if secret.is_empty() {
        return output;
    }
    redacted_answers(&output, &secret).unwrap_or_else(|| REDACTED.to_string())
}

/// Anything but an absent, `null` or `false` flag counts as secret.
pub(super) fn has_secret(input: &Value) -> bool {
    input.get("questions").and_then(Value::as_array).into_iter().flatten().any(is_secret)
}

fn is_secret(question: &Value) -> bool {
    [question.get("isSecret"), question.get("is_secret")].into_iter().flatten().any(|v| !matches!(v, Value::Null | Value::Bool(false)))
}

fn redacted_answers(output: &str, secret: &[Option<&str>]) -> Option<String> {
    let mut v = serde_json::from_str::<Value>(output).ok()?;
    let answers = v.get_mut("answers")?.as_object_mut()?;
    for id in secret {
        // A question left unanswered has no entry.
        let Some(entry) = answers.get_mut((*id)?) else { continue };
        // Only the answer list is kept, so a free-text field beside it cannot carry the secret out.
        let n = entry.get("answers")?.as_array()?.len();
        *entry = json!({ "answers": vec![REDACTED; n] });
    }
    Some(v.to_string())
}
