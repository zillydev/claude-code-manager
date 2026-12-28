use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// What tells one state of the file from another without reading it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Signature {
    File { mtime: (i64, i64), len: u64, ino: u64 },
    Absent,
    Unreadable(io::ErrorKind),
}

impl Signature {
    pub(super) fn of(path: &Path) -> Signature {
        match std::fs::metadata(path) {
            Ok(m) => Signature::File { mtime: (m.mtime(), m.mtime_nsec()), len: m.len(), ino: m.ino() },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Signature::Absent,
            Err(e) => Signature::Unreadable(e.kind()),
        }
    }
}
