//! The one way a test appends to a session file: open, write and close, as Claude Code writes its `.jsonl`. macOS
//! reports no write through a handle still open, so a live tail would never wake for it (kb
//! `macos/fsevents-open-file-writes`).

use std::io::Write;
use std::path::Path;

/// Appends `text` to `path`, closing the file before it returns.
pub fn append(path: &Path, text: &str) {
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    file.write_all(text.as_bytes()).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}
