use super::*;
use std::process::{Command, Stdio};
use std::time::Duration;

const CRASH: &str = "CCM_TEST_CRITICAL_PANIC";

pub(super) fn inject_panic() {
    if let Ok(target) = std::env::var(CRASH)
        && std::thread::current().name() == Some(target.as_str())
    {
        panic!("critical failure in {target}");
    }
}

#[test]
fn critical_threads_exit_nonzero() {
    if std::env::var_os(CRASH).is_some() {
        let cfg = OrchConfig::in_dir(&std::env::current_dir().unwrap());
        super::serve(cfg, |_| {}).unwrap();
        return;
    }
    for name in ["ccm-orch-daemon", "ccm-orch-accept"] {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "daemon::tests::critical_threads_exit_nonzero",
                "--nocapture",
            ])
            .env_clear()
            .env(CRASH, name)
            .env("HOME", dir.path())
            .current_dir(dir.path())
            .stderr(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        if !ccm_core::timing::poll_until(Duration::from_secs(5), || {
            child.try_wait().unwrap().is_some()
        }) {
            child.kill().unwrap();
        }
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{name}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(&format!("critical failure in {name}")),
            "{out:?}"
        );
    }
}
