//! Open in Zed: the CLI lookup order, a gone folder refused before anything runs, the recording opener, and the real
//! opener running a stub `zed` from a temp PATH under a temp system root, so the real Zed is never found or launched.

use std::path::{Path, PathBuf};

use ccm_core::persist::{Opener, RecordingOpener, ZedOpener, open_in_zed, zed_cli};

use super::{read, temp};

fn stub(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("mkdir: {e}"));
    }
    std::fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap_or_else(|e| panic!("write stub: {e}"));
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|e| panic!("chmod: {e}"));
}

const BUNDLE: &str = "Applications/Zed.app/Contents/MacOS/cli";

#[test]
fn the_app_bundles_come_before_path_and_empty_path_entries_are_not_the_working_directory() {
    let dir = temp();
    let (root, home, bin) = (dir.path().join("root"), dir.path().join("home"), dir.path().join("bin"));
    let path_var = format!("{}::{}", dir.path().join("empty").display(), bin.display());
    let found = || zed_cli(&root, Some(&home), Some(&path_var), Path::is_file);
    assert_eq!(found(), None);
    stub(&bin.join("zed"), "exit 0");
    assert_eq!(found(), Some(bin.join("zed")));
    stub(&home.join(BUNDLE), "exit 0");
    assert_eq!(found(), Some(home.join(BUNDLE)));
    stub(&root.join(BUNDLE), "exit 0");
    assert_eq!(found(), Some(root.join(BUNDLE)));
    assert_eq!(zed_cli(&root, None, Some(":"), |p| p == Path::new("zed")), None);
}

#[test]
fn a_folder_that_is_gone_is_refused_and_the_recording_opener_only_records() {
    let dir = temp();
    let opener = RecordingOpener::new();
    let gone = dir.path().join("gone").display().to_string();
    assert_eq!(open_in_zed(&opener, &gone), Err(format!("{gone} no longer exists")));
    let file = dir.path().join("file");
    std::fs::write(&file, "").unwrap_or_else(|e| panic!("{e}"));
    assert!(open_in_zed(&opener, &file.display().to_string()).is_err(), "a file is not a folder");
    assert!(opener.effects().is_empty());
    let here = dir.path().display().to_string();
    assert_eq!(open_in_zed(&opener, &here), Ok(()));
    assert_eq!(opener.effects(), [("zed".to_owned(), here)]);
}

fn stub_opener(dir: &Path, script: &str) -> ZedOpener {
    let bin = dir.join("bin");
    stub(&bin.join("zed"), script);
    ZedOpener::with_system_root(dir.join("root"), Some(dir.join("home")), Some(bin.display().to_string()))
}

#[test]
fn the_real_opener_runs_the_cli_with_a_new_window_flag() {
    let dir = temp();
    let opener = stub_opener(dir.path(), r#"printf '%s\n' "$@" > "$(dirname "$0")/args""#);
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(open_in_zed(&opener, &project.display().to_string()), Ok(()));
    assert_eq!(read(&dir.path().join("bin/args")), format!("-n\n{}\n", project.display()));
}

#[test]
fn a_failing_cli_reports_its_stderr_and_a_missing_one_says_zed_is_not_installed() {
    let dir = temp();
    let opener = stub_opener(dir.path(), "echo 'no such workspace' >&2; exit 3");
    let err = opener.open_zed(dir.path()).err().unwrap_or_else(|| panic!("the stub failed"));
    assert_eq!(err, format!("Zed couldn't open {}: no such workspace", dir.path().display()));

    let none = ZedOpener::with_system_root(dir.path().join("root"), None, Some(String::new()));
    assert_eq!(none.cli(), None::<PathBuf>);
    let err = none.open_zed(dir.path()).err().unwrap_or_else(|| panic!("no cli, no open"));
    assert!(err.starts_with("Zed isn't installed"), "{err}");
}
