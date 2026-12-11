//! The recorded Claude wire corpus the app's tests share: `client/crates/ccm-core/tests/fixtures/claude-wire/`, one
//! `scripts/record` capture per scenario. Each row after the `meta` line is one stream (`stdin`, `stdout`, `stderr`,
//! or `file` with the `path` it was appended to under the project dir); this crate reads the `file` stream.

use std::path::{Path, PathBuf};

use serde_json::Value;

pub fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../client/crates/ccm-core/tests/fixtures/claude-wire")
}

/// Every capture's name (`question`, without `.jsonl`), sorted.
pub fn names() -> Vec<String> {
    let dir = dir();
    let entries = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let mut names: Vec<String> =
        entries.filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".jsonl").map(str::to_string)).collect();
    names.sort();
    names
}

/// A capture's rows, by name under [`dir`] (`sessions/slash-tui`) or by path.
pub fn rows(capture: &str) -> Vec<Value> {
    let path = if Path::new(capture).is_absolute() { PathBuf::from(capture) } else { dir().join(format!("{capture}.jsonl")) };
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}"))).collect()
}

/// The lines of one stream, parsed.
pub fn stream(rows: &[Value], stream: &str) -> Vec<Value> {
    rows.iter()
        .filter_map(|v| v.get(stream).and_then(Value::as_str))
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect()
}

/// The session's own file as the CLI wrote it: the `file` lines of the first path, since a subagent's file lives in a
/// folder beside the session's.
pub fn session_file(rows: &[Value]) -> String {
    let mut main: Option<&str> = None;
    let mut text = String::new();
    for v in rows {
        let (Some(line), Some(path)) = (v["file"].as_str(), v["path"].as_str()) else { continue };
        if path.contains('/') || *main.get_or_insert(path) != path {
            continue;
        }
        text.push_str(line);
        text.push('\n');
    }
    text
}

#[test]
fn the_captures_live_in_one_corpus() {
    let stray = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/claude-wire");
    assert!(!stray.exists(), "{}: record into {} (scripts/record), the one corpus", stray.display(), dir().display());
}
