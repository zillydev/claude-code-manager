//! A Codex question answered `isSecret`, read through `ccm` from the rollout under `crates/core/testdata/codex/secret/`,
//! which holds the answer in clear: reading and finding show the public answer beside it and never the secret.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

const SECRET: &str = "SYNTHETIC_ANSWER_47";
const REDACTED: &str = r#"{"answers":{"language":{"answers":["Rust"]},"private":{"answers":["[redacted]"]}}}"#;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn ccm(dir: &Path, args: &[&str]) -> String {
    let codex = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/testdata/codex/secret");
    let out = Command::new(env!("CARGO_BIN_EXE_ccm"))
        .env("CLAUDE_CODE_MANAGER_CONFIG_DIR", dir.join("config"))
        .arg("--root")
        .arg(dir.join("claude"))
        .arg("--agy-root")
        .arg(dir.join("agy"))
        .arg("--codex-root")
        .arg(codex)
        .arg("--cache-dir")
        .arg(dir.join("cache"))
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "ccm {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn reading_and_finding_a_codex_session_show_the_public_answer_and_never_the_secret_one() {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = Dir(std::env::temp_dir().join(format!("ccm-codex-secret-{}-{stamp}", std::process::id())));
    for root in ["claude/projects", "agy"] {
        std::fs::create_dir_all(dir.0.join(root)).unwrap();
    }
    let read = ccm(&dir.0, &["session", "read", "01a26651", "--detail", "full"]);
    assert!(read.contains(REDACTED) && !read.contains(SECRET), "{read}");

    for find in [&["session", "find", "01a26651"][..], &["sessions", "find"][..]] {
        let secret = ccm(&dir.0, &[find, &[SECRET, "--in", "results"]].concat());
        assert!(secret.starts_with(&format!("no match for /{SECRET}/")), "{find:?} {secret}");
        let public = ccm(&dir.0, &[find, &[r#""Rust""#, "--in", "results", "-F"]].concat());
        assert!(public.contains(REDACTED), "{find:?} {public}");
    }
}
