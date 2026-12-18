//! A Claude session with a multi-message assistant turn spanning several minutes, exercising Style A + Rule 1:
//! Step 1 (10:00 text + Read) -> Step 2 (10:00 text + Grep) -> Step 3 (10:00 Read) -> Step 4 (10:02 Bash) -> Step 5 (10:05 text).

use std::path::Path;

use serde_json::{Value, json};

use super::Seed;
use super::fixtures::write_session;

pub const NAME: &str = "reply-timestamps";

const ID: &str = "8b32ac01-4e8a-4f60-9b2d-3c5e7a9f1b06";

pub fn uuid(n: u32) -> String {
    format!("8b32ac01-0000-4000-8000-{n:012}")
}

pub fn with_reply_timestamps(seed: Seed) -> Seed {
    seed.copy(|root, ids| _ = ids.insert(NAME.into(), session(root)))
}

fn line(n: u32, parent: Option<u32>, ts: &str, body: Value) -> String {
    let mut v = json!({
        "uuid": uuid(n),
        "parentUuid": parent.map(uuid),
        "isSidechain": false,
        "timestamp": ts,
        "sessionId": ID,
        "cwd": "/work",
        "version": "2.1.347",
        "userType": "external",
    });
    if let (Some(v), Some(body)) = (v.as_object_mut(), body.as_object()) {
        v.extend(body.clone());
    }
    v.to_string()
}

fn session(dir: &Path) -> String {
    let prompt = |text: &str| json!({ "type": "user", "message": { "role": "user", "content": text } });
    let reply = |id: &str, content: Value, ctx: u64| {
        let usage = json!({ "input_tokens": ctx, "output_tokens": 40, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0 });
        json!({ "type": "assistant", "message": { "id": id, "role": "assistant", "model": "claude-opus-5-5", "content": content, "usage": usage }, "effort": "high" })
    };
    let text = |t: &str| json!([{ "type": "text", "text": t }]);
    let tool = |id: &str, name: &str, input: Value| json!([{ "type": "tool_use", "id": id, "name": name, "input": input }]);
    let result = |id: &str, content: &str| json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": content }] } });
    let raw = [
        line(1, None, "2026-12-18T10:00:00.000Z", prompt("Trace how assistant turns merge and run the suite.")),
        // Step 1 at 10:00 AM (covered by turn header)
        line(2, Some(1), "2026-12-18T10:00:02.000Z", reply("msg_1", text("Step 1: Let me check join.rs first."), 124_000)),
        line(
            3,
            Some(2),
            "2026-12-18T10:00:03.000Z",
            reply("msg_1", tool("t1", "Read", json!({ "file_path": "crates/core/src/session/render/join.rs" })), 124_000),
        ),
        line(4, Some(3), "2026-12-18T10:00:04.000Z", result("t1", "pub(crate) fn push_turn() {}")),
        // Step 2 at 10:00 AM (same minute, new assistant text -> shows 10:00 AM)
        line(5, Some(4), "2026-12-18T10:00:18.000Z", reply("msg_2", text("Step 2: Found it; searching callers next."), 128_000)),
        line(6, Some(5), "2026-12-18T10:00:19.000Z", reply("msg_2", tool("t2", "Grep", json!({ "pattern": "push_turn" })), 128_000)),
        line(7, Some(6), "2026-12-18T10:00:20.000Z", result("t2", "client/crates/ccm-core/src/store/turns.rs")),
        // Step 3 at 10:00 AM (tool-only, same minute -> no duplicate timestamp)
        line(
            8,
            Some(7),
            "2026-12-18T10:00:35.000Z",
            reply("msg_3", tool("t3", "Read", json!({ "file_path": "client/crates/ccm-core/src/store/turns.rs" })), 131_000),
        ),
        line(9, Some(8), "2026-12-18T10:00:36.000Z", result("t3", "pub(super) fn continue_reply() {}")),
        // Step 4 at 10:02 AM (tool-only, minute jumped -> shows 10:02 AM)
        line(10, Some(9), "2026-12-18T10:02:10.000Z", reply("msg_4", tool("t4", "Bash", json!({ "command": "make test" })), 135_000)),
        line(11, Some(10), "2026-12-18T10:04:55.000Z", result("t4", "all tests passed")),
        // Step 5 at 10:05 AM (final text, new minute -> shows 10:05 AM)
        line(
            12,
            Some(11),
            "2026-12-18T10:05:04.000Z",
            reply("msg_5", text("Step 5: All tests pass. Every message boundary now preserves its timestamp."), 142_000),
        ),
    ]
    .join("\n")
        + "\n";
    write_session(ID, "/work", None, &raw, dir);
    ID.to_owned()
}
