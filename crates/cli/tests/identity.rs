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
