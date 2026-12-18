//! A Claude session exercising every tool-call context-token tier and shape: small exact (+420), normal exact (+4.2k),
//! parallel proportional split (~), amber warning (+14.8k), red danger (+28.4k), shell diff badge beside tokens
//! (`2 files +2 −1 · +2.1k`), and an unfollowed settled call falling back to `~` estimate.

use std::path::Path;

use serde_json::{Value, json};

use super::Seed;
use super::fixtures::write_session;

pub const NAME: &str = "tool-tokens";

const ID: &str = "9a4f15c0-4e8a-4f60-9b2d-3c5e7a9f1b05";

pub fn uuid(n: u32) -> String {
    format!("9a4f15c0-0000-4000-8000-{n:012}")
}

pub fn with_tool_tokens(seed: Seed) -> Seed {
    seed.copy(|root, ids| _ = ids.insert(NAME.into(), session(root)))
}

fn line(n: u32, parent: Option<u32>, body: Value) -> String {
    let mut v = json!({
        "uuid": uuid(n),
        "parentUuid": parent.map(uuid),
        "isSidechain": false,
        "timestamp": format!("2026-12-18T10:00:{n:02}.000Z"),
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
    let tool = |id: &str, name: &str, input: Value| json!([{ "type": "tool_use", "id": id, "name": name, "input": input }]);
    let result = |id: &str, content: &str| json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": content }] } });
    let bash_result = |id: &str| {
        json!({
            "type": "user",
            "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": "applied" }] },
            "toolUseResult": {
                "stdout": "applied",
                "stderr": "",
                "interrupted": false,
                "bashEditDiff": {
                    "files": [
                        { "filePath": "/work/a.rs", "hunks": [{ "oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 2, "lines": ["-old", "+new1", "+new2"] }] },
                        { "filePath": "/work/b.rs", "hunks": [{ "oldStart": 1, "oldLines": 0, "newStart": 1, "newLines": 0, "lines": [] }] }
                    ],
                    "moreFiles": 0
                }
            }
        })
    };
    let raw = [
        line(1, None, prompt("Inspect the renderer and apply the patch.")),
        // +420 (small exact)
        line(2, Some(1), reply("msg_1", tool("t_glob", "Glob", json!({ "pattern": "crates/core/src/session/**/*.rs" })), 85_000)),
        line(3, Some(2), result("t_glob", "crates/core/src/session/render.rs")),
        // +4.2k (normal exact)
        line(4, Some(3), reply("msg_2", tool("t_join", "Read", json!({ "file_path": "crates/core/src/session/render/join.rs" })), 85_420)),
        line(5, Some(4), result("t_join", "pub(crate) fn push_turn() {}")),
        // Parallel split totaling 10_000 (~3.2k / ~6.8k)
        line(6, Some(5), reply("msg_3", tool("t_p1", "Read", json!({ "file_path": "crates/core/src/store/codex/read.rs" })), 89_620)),
        line(
            7,
            Some(6),
            reply("msg_3", tool("t_p2", "Read", json!({ "file_path": "crates/core/src/store/agy/transcript/render.rs" })), 89_620),
        ),
        line(8, Some(7), result("t_p1", &"a".repeat(3_150))),
        line(9, Some(8), result("t_p2", &"b".repeat(6_750))),
        // +14.8k (amber warning)
        line(10, Some(9), reply("msg_4", tool("t_warn", "Read", json!({ "file_path": "crates/core/src/session/render.rs" })), 99_620)),
        line(11, Some(10), result("t_warn", "long file contents")),
        // +28.4k (red danger)
        line(12, Some(11), reply("msg_5", tool("t_danger", "Bash", json!({ "command": "cargo test -p ccm-ui -- --nocapture" })), 114_420)),
        line(13, Some(12), result("t_danger", "verbose test logs")),
        // +2.1k beside `2 files +2 −1`
        line(14, Some(13), reply("msg_6", tool("t_diff", "Bash", json!({ "command": "git apply fix.patch && cargo fmt" })), 142_820)),
        line(15, Some(14), bash_result("t_diff")),
        // Final prose settling msg_6 (+2_100)
        line(
            16,
            Some(15),
            reply(
                "msg_7",
                json!([{ "type": "text", "text": "Found the two places where turns merge. Ready to wire the fields." }]),
                144_920,
            ),
        ),
        // Second turn: unfollowed settled call (fallback `~` estimate)
        line(17, Some(16), prompt("Run a quick check.")),
        line(18, Some(17), reply("msg_8", tool("t_est", "Bash", json!({ "command": "git status" })), 145_100)),
        line(19, Some(18), result("t_est", &"s".repeat(2_980))),
    ]
    .join("\n")
        + "\n";
    write_session(ID, "/work", None, &raw, dir);
    ID.to_owned()
}
