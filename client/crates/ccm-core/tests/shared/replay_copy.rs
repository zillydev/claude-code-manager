//! The `ccm-replay` a test binary starts its CLIs from: a copy, since every `cargo build` or `cargo test` that names the
//! bin replaces `target/debug/ccm-replay`, even with nothing to compile, and a CLI started in between finds no file.

use std::fs::File;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The copy of `built` in `dir`, named by its build so every process that asks for that build shares one.
pub fn copy_of(built: &Path, dir: &Path) -> PathBuf {
    copy_opened(|| File::open(built), dir)
}

/// As `copy_of`, with `open` asked again until it gives the built file.
pub fn copy_opened(mut open: impl FnMut() -> std::io::Result<File>, dir: &Path) -> PathBuf {
    let mut opened = open();
    ccm_core::timing::poll_until(Duration::from_secs(5), || {
        if opened.is_err() {
            opened = open();
        }
        opened.is_ok()
    });
    let mut source = opened.unwrap_or_else(|e| panic!("cargo left no ccm-replay: {e}"));
    let build = source.metadata().unwrap_or_else(|e| panic!("the built ccm-replay: {e}"));
    let copy = dir.join(format!("ccm-replay-{}-{}-{}", build.mtime(), build.mtime_nsec(), build.len()));
    if copy.is_file() {
        return copy;
    }
    std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let mut new = tempfile::NamedTempFile::new_in(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    std::io::copy(&mut source, &mut new).unwrap_or_else(|e| panic!("{}: {e}", new.path().display()));
    let executable = std::fs::Permissions::from_mode(0o755);
    new.as_file().set_permissions(executable).unwrap_or_else(|e| panic!("{}: {e}", new.path().display()));
    new.persist(&copy).unwrap_or_else(|e| panic!("{}: {e}", copy.display()));
    copy
}
