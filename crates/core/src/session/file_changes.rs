//! Files a shell command changed, as Claude Code records them beside its result (`toolUseResult.bashEditDiff`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileChanges {
    #[serde(default)]
    pub files: Vec<FileChange>,
    /// Changed files Claude Code left out of `files`.
    #[serde(default, rename(deserialize = "moreFiles"))]
    pub more: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileChange {
    #[serde(rename(deserialize = "filePath"))]
    pub path: String,
    /// The command created the file rather than changing it.
    #[serde(default)]
    pub created: bool,
    #[serde(default)]
    pub hunks: Vec<Hunk>,
}

/// One unified-diff hunk; each line keeps its ` `, `+` or `-` prefix.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all(deserialize = "camelCase"))]
pub struct Hunk {
    pub old_start: u64,
    pub old_lines: u64,
    pub new_start: u64,
    pub new_lines: u64,
    pub lines: Vec<String>,
}

/// The hunks of a unified diff of one file. Each runs for the lines its header counts, so a changed line that looks like
/// a header stays a line.
pub fn hunks(patch: &str) -> Vec<Hunk> {
    let mut out: Vec<Hunk> = Vec::new();
    let (mut old, mut new) = (0, 0);
    for line in patch.lines() {
        if old == 0 && new == 0 {
            if let Some(hunk) = hunk_header(line) {
                (old, new) = (hunk.old_lines, hunk.new_lines);
                out.push(hunk);
            }
            continue;
        }
        let (from_old, from_new) = match line.as_bytes().first() {
            Some(b'-') => (1, 0),
            Some(b'+') => (0, 1),
            // `\ No newline at end of file` is a remark, not a line.
            Some(b'\\') => continue,
            _ => (1, 1),
        };
        (old, new) = (old.saturating_sub(from_old), new.saturating_sub(from_new));
        if let Some(hunk) = out.last_mut() {
            // An empty line of context, its space trimmed off.
            hunk.lines.push(if line.is_empty() { " " } else { line }.to_owned());
        }
    }
    out
}

/// `@@ -<start>[,<lines>] +<start>[,<lines>] @@`, its lines still to come.
fn hunk_header(line: &str) -> Option<Hunk> {
    let (old, rest) = line.strip_prefix("@@ -")?.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let range = |s: &str| match s.split_once(',') {
        Some((start, lines)) => Some((start.parse().ok()?, lines.parse().ok()?)),
        None => Some((s.parse().ok()?, 1)),
    };
    let ((old_start, old_lines), (new_start, new_lines)) = (range(old)?, range(new)?);
    Some(Hunk { old_start, old_lines, new_start, new_lines, lines: Vec::new() })
}

/// The file changes a tool result line records, or `None` when it records none.
pub fn from_tool_use_result(value: Option<&serde_json::Value>) -> Option<FileChanges> {
    let diff = value?.get("bashEditDiff")?;
    let changes = FileChanges::deserialize(diff).ok()?;
    (!changes.files.is_empty() || changes.more > 0).then_some(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn result_with(diff: serde_json::Value) -> serde_json::Value {
        json!({ "stdout": "done", "stderr": "", "interrupted": false, "bashEditDiff": diff })
    }

    #[test]
    fn reads_each_changed_file_and_its_hunks() {
        let v = result_with(json!({
            "files": [{
                "filePath": "/repo/CHANGELOG.md",
                "hunks": [{ "oldStart": 8, "oldLines": 2, "newStart": 8, "newLines": 3, "lines": [" a", "+b", " c"] }]
            }],
            "moreFiles": 0,
            "changedFiles": ["/repo/CHANGELOG.md"]
        }));
        let changes = from_tool_use_result(Some(&v)).expect("changes");
        assert_eq!(changes.more, 0);
        assert_eq!(
            changes.files,
            vec![FileChange {
                path: "/repo/CHANGELOG.md".into(),
                created: false,
                hunks: vec![Hunk {
                    old_start: 8,
                    old_lines: 2,
                    new_start: 8,
                    new_lines: 3,
                    lines: vec![" a".into(), "+b".into(), " c".into()],
                }],
            }]
        );
    }

    #[test]
    fn marks_a_created_file() {
        let v = result_with(json!({
            "files": [{
                "filePath": "/repo/new.rs",
                "created": true,
                "hunks": [{ "oldStart": 0, "oldLines": 0, "newStart": 1, "newLines": 1, "lines": ["+fn main() {}"] }]
            }],
            "moreFiles": 0
        }));
        assert!(from_tool_use_result(Some(&v)).expect("changes").files[0].created);
    }

    #[test]
    fn a_shared_record_without_files_is_none() {
        let v = result_with(json!({ "files": [], "moreFiles": 0, "shared": true }));
        assert_eq!(from_tool_use_result(Some(&v)), None);
    }

    #[test]
    fn only_files_left_out_still_counts() {
        let v = result_with(json!({ "files": [], "moreFiles": 3 }));
        assert_eq!(from_tool_use_result(Some(&v)).map(|c| c.more), Some(3));
    }

    #[test]
    fn a_result_without_a_bash_diff_is_none() {
        assert_eq!(from_tool_use_result(None), None);
        assert_eq!(from_tool_use_result(Some(&json!("Error: exit 1"))), None);
        let edit = json!({ "filePath": "/repo/a.rs", "structuredPatch": [] });
        assert_eq!(from_tool_use_result(Some(&edit)), None);
    }

    #[test]
    fn a_malformed_bash_diff_is_none() {
        let v = result_with(json!({ "files": "nope" }));
        assert_eq!(from_tool_use_result(Some(&v)), None);
    }

    #[test]
    fn a_unified_diff_splits_into_the_hunks_its_headers_count() {
        let patch = "Index: a.sql\n===\n--- a.sql\n+++ a.sql\n@@ -1,3 +1,2 @@\n one\n--- a comment\n-two\n\\ No newline at end of file\n+++ b\n@@ -9,2 +8 @@ fn x\n-gone\n\n";
        let hunk = |old_start, old_lines, new_start, new_lines, lines: &[&str]| Hunk {
            old_start,
            old_lines,
            new_start,
            new_lines,
            lines: lines.iter().map(|l| (*l).to_owned()).collect(),
        };
        assert_eq!(hunks(patch), [hunk(1, 3, 1, 2, &[" one", "--- a comment", "-two", "+++ b"]), hunk(9, 2, 8, 1, &["-gone", " "])]);
        assert_eq!(hunks("--- a\n+++ b\nBinary files differ\n"), []);
    }

    #[test]
    fn serializes_for_the_frontend_in_snake_case() {
        let v = result_with(json!({
            "files": [{ "filePath": "/a", "hunks": [{ "oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 1, "lines": ["-x", "+y"] }] }],
            "moreFiles": 2
        }));
        let out = serde_json::to_value(from_tool_use_result(Some(&v)).expect("changes")).unwrap();
        assert_eq!(out["more"], 2);
        assert_eq!(out["files"][0]["path"], "/a");
        assert_eq!(out["files"][0]["created"], false);
        assert_eq!(out["files"][0]["hunks"][0]["new_start"], 1);
    }
}
