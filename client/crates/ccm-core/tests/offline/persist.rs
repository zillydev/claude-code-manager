//! `persist`: the config, meta, composer, returned- and pending-prompts, chat-info and status files against temp config
//! dirs, and the Zed opener against a stub CLI on a temp PATH. Nothing here reads the user's own config dir or launches Zed.

mod composer;
mod config;
mod infos;
mod meta;
mod meta_merge;
mod meta_props;
mod parents;
mod pending;
mod returned;
mod status;
mod zed;

use std::path::Path;

use tempfile::TempDir;

fn temp() -> TempDir {
    tempfile::tempdir().unwrap_or_else(|e| panic!("temp dir: {e}"))
}

/// The file names in `dir`, sorted.
fn names_in(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()));
    let mut names: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

/// Makes `path` unreadable to this process (a read fails with PermissionDenied, not NotFound) until `restore`.
fn make_unreadable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).unwrap_or_else(|e| panic!("chmod: {e}"));
}

fn restore(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap_or_else(|e| panic!("chmod: {e}"));
}

/// Makes the directory `dir` refuse new files to this process until `restore_dir`.
fn make_unwritable(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap_or_else(|e| panic!("chmod: {e}"));
}

fn restore_dir(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|e| panic!("chmod: {e}"));
}
