use super::*;
use claude_code_manager_core::store::opencode::Home;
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

/// The login shell's exports move all three readers of OpenCode's folders, and this process's own stand over them.
#[test]
fn the_disk_reader_the_root_check_and_the_engine_use_one_opencode_home() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = OrchConfig::in_dir(dir.path());
    let (sandbox, own_roots) = (cfg.opencode.clone().unwrap(), cfg.session_roots());
    assert!(sandbox.db.starts_with(dir.path().join("opencode")));
    let login = |vars: &[(&str, &str)]| -> Vec<(String, String)> {
        vars.iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    };
    cfg.use_login(&login(&[("PATH", "/bin"), ("CODEX_HOME", "/x")]), |_| None)
        .unwrap();
    assert_eq!(
        cfg.opencode.as_ref(),
        Some(&sandbox),
        "nothing exported moves OpenCode"
    );

    let exported = login(&[
        ("OPENCODE_DB", "/login/my.db"),
        ("OPENCODE_CONFIG_DIR", "/login/config"),
        ("XDG_STATE_HOME", "/login"),
    ]);
    let own = |key: &str| (key == "XDG_STATE_HOME").then(|| "/own".into());
    cfg.use_login(&exported, own).unwrap();
    let home = cfg.opencode.clone().unwrap();
    assert_eq!(
        [&home.db, &home.config, &home.state],
        ["/login/my.db", "/login/config", "/own/opencode"].map(std::path::Path::new)
    );
    let clock: ccm_core::hosts::Clock = Arc::new(|| 0);
    let engine = real(&cfg, Arc::new(LoginEnv::with_path(None)), clock);
    let read: [Option<Home>; 2] = [disk::roots(&cfg).opencode, engine.opencode];
    assert_eq!(read, [Some(home.clone()), Some(home)]);
    assert!(
        cfg.session_roots().refuse(&own_roots, true),
        "a caller on the old folders"
    );
    assert!(!cfg.session_roots().refuse(&own_roots, false));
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
