use super::*;
use ccm_ui::{UpdateHost, UpdateState};
use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

pub(super) fn executable(path: &Path, script: &str) -> io::Result<()> {
    fs::write(path, script)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

pub(super) fn bundle(root: &Path, build: &str, script: &str) -> io::Result<PathBuf> {
    let dir = root.join("Contents/MacOS");
    fs::create_dir_all(&dir)?;
    fs::write(
        root.join("Contents/Info.plist"),
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
    <plist version="1.0"><dict>
    <key>CFBundleIdentifier</key><string>{}</string>
    <key>CFBundleShortVersionString</key><string>1.2</string>
    <key>CFBundleVersion</key><string>{build}</string>
    <key>CCMCommit</key><string>abc&amp;def</string>
    <key>CFBundleExecutable</key><string>Manager</string>
    </dict></plist>"#,
            plist::ID
        ),
    )?;
    let exe = dir.join("Manager");
    executable(&exe, script)?;
    executable(&dir.join("ccm"), "#!/bin/sh\n[ \"$1\" = _attach ] || exit 1\necho /fake.socket\n")?;
    Ok(exe)
}

#[test]
fn parses_plist_and_rejects_wrong_identity_or_escaped_executable() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("Fixture.app");
    let exe = bundle(&root, "12", "#!/bin/sh\n")?;
    assert_eq!(plist::root(&exe, None).as_ref(), Some(&root));
    assert!(plist::root(&tmp.path().join("Manager"), None).is_none());
    let target = plist::read(&root)?;
    assert_eq!(target.executable, exe);
    assert_eq!(target.identity.version, "1.2");
    assert_eq!(target.identity.commit, "abc&def");
    assert_eq!(target.identity.build, "12");
    let plist = root.join("Contents/Info.plist");
    let text = fs::read_to_string(&plist)?;
    for invalid in [
        text.replace(plist::ID, "another.id"),
        text.replace("Manager", "../MacOS/Manager"),
        text.replace("CCMCommit", "Other"),
        "<dict>".into(),
    ] {
        fs::write(&plist, invalid)?;
        assert!(plist::read(&root).is_err());
    }
    Ok(())
}

#[test]
fn watch_override_and_failure_in_isolated_environment() -> io::Result<()> {
    if let Some(dir) = std::env::var_os("CCM_UPDATE_TEST_DIR") {
        let config = PathBuf::from(dir);
        let host = MacUpdateHost::detect(&config).ok_or_else(|| io::Error::other("CCM_WATCH_BUNDLE ignored"))?;
        let target = host.running().ok_or_else(|| io::Error::other("missing identity"))?;
        assert_eq!(host.poll(), UpdateState::Failed { target, reason: "test failure".into() });
        host.dismiss_failure();
        assert_eq!(host.force_poll(), UpdateState::Current);
        assert!(!config.join(handoff::FAILURE).exists());
        return Ok(());
    }
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("Fixture.app");
    bundle(&root, "1", "#!/bin/sh\n")?;
    fs::write(tmp.path().join(handoff::FAILURE), r#"{"reason":"test failure"}"#)?;
    let status = Command::new(std::env::current_exe()?)
        .args(["--exact", "update::tests::watch_override_and_failure_in_isolated_environment"])
        .env("CCM_WATCH_BUNDLE", &root)
        .env("CCM_UPDATE_TEST_DIR", tmp.path())
        .status()?;
    assert!(status.success() && !tmp.path().join(handoff::FAILURE).exists());
    Ok(())
}

pub(super) fn until(condition: impl FnMut() -> bool) {
    assert!(ccm_core::timing::poll_until(Duration::from_secs(3), condition), "timed out awaiting a helper result");
}
