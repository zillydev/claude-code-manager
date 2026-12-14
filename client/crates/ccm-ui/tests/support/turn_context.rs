//! A Claude session whose replies report the context window each filled: a first answer, a tool-calling reply that
//! jumps, a small follow-up, a compaction, a reply whose usage is all zeros and one after it that dropped.

use std::path::Path;

use serde_json::{Value, json};

use super::Seed;
use super::fixtures::write_session;

/// The session's name among the fixtures' ids.
pub const NAME: &str = "turn-context";
/// Each reply's head line and the footer it draws (`None`: no usage, no footer).
pub const REPLIES: [(u32, Option<&str>); 5] = [
    (2, Some("14k context")),
    (4, Some("142k context (+128k)")),
    (8, Some("148k context (+6k)")),
    (12, None),
    (14, Some("15k context (\u{2212}133k)")),
];

const ID: &str = "7d1c3b52-4e8a-4f60-9b2d-3c5e7a9f1b04";

pub fn uuid(n: u32) -> String {
    format!("7d1c3b52-0000-4000-8000-{n:012}")
}

/// `seed` on a copy of the fixtures that holds the session too.
pub fn with_turn_context(seed: Seed) -> Seed {
    seed.copy(|root, ids| _ = ids.insert(NAME.into(), session(root)))
}

fn line(n: u32, parent: Option<u32>, body: Value) -> String {
    let mut v = json!({
        "uuid": uuid(n),
        "parentUuid": parent.map(uuid),
        "isSidechain": false,
        "timestamp": format!("2026-12-06T10:00:{n:02}.000Z"),
        "sessionId": ID,
        "cwd": "/work",
        "version": "2.1.337",
        "userType": "external",
    });
    if let (Some(v), Some(body)) = (v.as_object_mut(), body.as_object()) {
        v.extend(body.clone());
    }
    v.to_string()
}

fn session(dir: &Path) -> String {
    let prompt = |text: &str| json!({ "type": "user", "message": { "role": "user", "content": text } });
    // A request that read `input` fresh, wrote `write` to the cache and read `read` from it.
    let reply = |id: &str, content: Value, [input, write, read]: [u64; 3]| {
        let usage =
            json!({ "input_tokens": input, "output_tokens": 40, "cache_creation_input_tokens": write, "cache_read_input_tokens": read });
        json!({ "type": "assistant", "message": { "id": id, "role": "assistant", "model": "claude-opus-5-5", "content": content, "usage": usage } })
    };
    let text = |t: &str| json!([{ "type": "text", "text": t }]);
    let read = json!([{ "type": "tool_use", "id": "toolu_render", "name": "Read", "input": { "file_path": "crates/core/src/session/render.rs" } }]);
    let result = json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "toolu_render", "content": "pub struct SessionStats { … }" }] } });
    let boundary = json!({ "type": "system", "subtype": "compact_boundary", "content": "Conversation compacted", "compactMetadata": { "trigger": "manual", "preTokens": 148_909 } });
    let summary = json!({ "type": "user", "isCompactSummary": true, "message": { "role": "user", "content": "Summary: context_tokens is per session today." } });
    let raw = [
        line(1, None, prompt("Where is context_tokens computed today?")),
        line(2, Some(1), reply("msg_a", text("It lives on `SessionStats` as a session-level figure, updated as each turn folds."), [3, 14_300, 0])),
        line(3, Some(2), prompt("Check render.rs and confirm how Claude calculates it.")),
        line(4, Some(3), reply("msg_b", read, [2, 500, 14_300])),
        line(5, Some(4), result),
        line(
            6,
            Some(5),
            reply(
                "msg_c",
                text("Read `render.rs` — `SessionStats::context_tokens` is computed in `fold` from the last non-synthetic assistant event's input + cache tokens."),
                [5, 128_000, 14_800],
            ),
        ),
        line(7, Some(6), prompt("Does Agy do the same thing?")),
        line(8, Some(7), reply("msg_d", text("Yes — Agy sums `input_tokens + cache_read_tokens` on the last non-zero `StepKind::Planner` step."), [4, 6_100, 142_805])),
        line(9, None, boundary),
        line(10, Some(9), summary),
        line(11, Some(10), prompt("And Codex?")),
        line(12, Some(11), reply("msg_e", text("Codex reads `token_usage_record`; this reply's request reported none."), [0, 0, 0])),
        line(13, Some(12), prompt("Now trim the footer copy.")),
        line(14, Some(13), reply("msg_f", text("Trimmed: after the compaction the footer shows the drop."), [15_200, 0, 0])),
    ]
    .join("\n")
        + "\n";
    write_session(ID, "/work", None, &raw, dir);
    ID.to_owned()
}
