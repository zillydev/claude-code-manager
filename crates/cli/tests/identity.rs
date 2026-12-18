//! The binary claude-code-manager-cli installs answers to `ccm`, the name the skills call.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

fn ccm(arg: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_ccm")).arg(arg).output().unwrap();
    assert!(out.status.success(), "ccm {arg}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn version_prints_ccm_and_the_crate_version() {
    assert_eq!(ccm("--version").trim(), format!("ccm {}", env!("CARGO_PKG_VERSION")));
}

#[test]
fn help_names_the_binary_ccm() {
    let help = ccm("--help");
    assert!(help.contains("Usage: ccm "), "{help}");
    assert!(!help.contains("claude-code-manager"), "{help}");
}

#[test]
fn shim_is_hidden_and_reports_bad_stdin_on_the_launch_pipe() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!ccm("--help").contains("_shim"));
    let out = Command::new(env!("CARGO_BIN_EXE_ccm"))
        .arg("_shim")
        .current_dir(dir.path())
        .env_clear()
        .env("HOME", dir.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.starts_with(b"ccm-shim: error: "), "{out:?}");
}
