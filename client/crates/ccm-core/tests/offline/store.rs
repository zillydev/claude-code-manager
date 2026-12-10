//! `ccm_core::store` against Claude and Agy roots built in temp folders: Claude from the fixture `.jsonl`s and lines
//! written here, Agy through crates/core's `testkit` (real SQLite and protobuf, as `agy` lays them out), and a folder's
//! git branch from temp repositories. Nothing reads the user's `~/.claude`, `~/.gemini` or caches, and nothing waits on
//! a clock: a live tail is awaited on its channel.

mod branch;
pub mod codex;
mod discover;
mod fidelity;
mod mutate;
mod replay;
mod search;
mod tail;
mod transcript;

use std::path::{Path, PathBuf};

use ccm_core::store::{DiscoverCache, Roots, SessionFile, Store};
use ccm_domain::SessionRow;
use serde_json::{Value, json};

/// The rich Claude session: a tool call and its result, a rewound branch, merged and queued prompts, a compaction
/// with its summary, a `!` command.
pub const RICH: &str = include_str!("../fixtures/store/rich.jsonl");
pub const RICH_ID: &str = "aaaaaaaa-1111-4111-8111-000000000001";

/// A temp folder with symlinks resolved, so paths match what the file watcher reports.
pub fn temp() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let path = dir.path().canonicalize().unwrap_or_else(|e| panic!("canonicalize: {e}"));
    (dir, path)
}

/// Message uuid `n` of the fixtures and the lines below.
pub fn u(n: u8) -> String {
    format!("00000000-0000-4000-8000-0000000000{n:02x}")
}

/// Writes `contents` as session `id` of project folder `project` under `<root>/projects`.
pub fn write_session(root: &Path, project: &str, id: &str, contents: &str) -> PathBuf {
    let dir = root.join("projects").join(project);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let path = dir.join(format!("{id}.jsonl"));
    std::fs::write(&path, contents).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    path
}

pub fn append(path: &Path, text: &str) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    file.write_all(text.as_bytes()).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

/// One `.jsonl` line, newline included.
pub fn line(mut v: Value, id: &str, n: u8, parent: Option<u8>, second: u32) -> String {
    let extra = json!({
        "uuid": u(n),
        "parentUuid": parent.map(u),
        "timestamp": format!("2026-11-30T11:{:02}:{:02}Z", second / 60, second % 60),
        "cwd": "/work/app",
        "sessionId": id,
    });
    if let (Some(obj), Some(extra)) = (v.as_object_mut(), extra.as_object()) {
        obj.extend(extra.clone());
    }
    format!("{v}\n")
}

pub fn user(text: &str) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": text } })
}

pub fn reply(message_id: &str, content: Value) -> Value {
    json!({
        "type": "assistant",
        "message": {
            "id": message_id, "model": "claude-opus-5-5", "role": "assistant", "content": content, "stop_reason": "end_turn",
            "usage": { "input_tokens": 10, "output_tokens": 5, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 100 },
        },
    })
}

pub fn text_reply(message_id: &str, text: &str) -> Value {
    reply(message_id, json!([{ "type": "text", "text": text }]))
}

pub fn store(claude: Option<&Path>, agy: Option<&Path>) -> Store {
    Store::new(Roots { claude: claude.map(Path::to_path_buf), agy: agy.map(Path::to_path_buf), codex: None }, DiscoverCache::in_memory())
}

pub fn rows(store: &Store) -> Vec<SessionRow> {
    store.discover().unwrap_or_else(|e| panic!("discover: {e}")).rows
}

pub fn row<'a>(rows: &'a [SessionRow], id: &str) -> &'a SessionRow {
    rows.iter().find(|r| r.id.as_str() == id).unwrap_or_else(|| panic!("no row {id} in {rows:#?}"))
}

pub fn file(rows: &[SessionRow], id: &str) -> SessionFile {
    SessionFile::from(row(rows, id))
}
