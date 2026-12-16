use super::{stderr, stdout, Env};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    os::unix::fs::{symlink, PermissionsExt},
    process::{Command, Stdio},
};

fn ok(mut cmd: Command) -> String {
    let out = cmd.output().unwrap();
    assert!(out.status.success(), "{cmd:?}: {}", stderr(&out));
    stdout(&out)
}

#[test]
fn machine_edits_preserve_device_and_session_settings_and_private_ids() {
    let env = Env::sandboxed();
    fs::create_dir_all(env.path("config")).unwrap();
    let path = env.path("config/config.json");
    let saved = json!({"theme":"light","unknown":41,"sessions":{"codex":{"sandbox":true}},"machines":[{"id":"fixed","label":"lab","sshTarget":"one","enabled":false}]});
    fs::write(&path, saved.to_string()).unwrap();
    ok(env.ccm(&[
        "machine",
        "add",
        "two",
        "--label",
        "Build Box",
        "--ccm-path",
        "~/tools/my ccm",
    ]));
    let list =
        || serde_json::from_str::<Value>(&ok(env.ccm(&["machine", "ls", "--json"]))).unwrap();
    assert_eq!(
        list(),
        json!([{"label":"lab","enabled":false,"ssh_target":"one","machine_id":"fixed","ccm_path":null},{"label":"Build Box","enabled":true,"ssh_target":"two","machine_id":null,"ccm_path":"~/tools/my ccm"}])
    );
    assert!(!env
        .run(&["machine", "add", "three", "--label", "LAB"])
        .status
        .success());
    assert!(!env.run(&["machine", "add", "two"]).status.success());
    assert!(!env.run(&["machine", "add", "--", "-V"]).status.success());
    assert!(ok(env.ccm(&["machine", "ls"])).contains("Build Box"));
    ok(env.ccm(&["machine", "rm", "Build Box"]));
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap()["sessions"],
        saved["sessions"]
    );
    ok(env.ccm(&["machine", "rm", "one"]));
    assert_eq!(list(), json!([]));
    let config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        (config["theme"].as_str(), config["unknown"].as_u64()),
        (Some("light"), Some(41))
    );
    assert!(!env.path("run/daemon.sock").exists());
    fs::write(&path, "{bad").unwrap();
    assert!(!env.run(&["machine", "add", "new"]).status.success());
    assert_eq!(fs::read_to_string(path).unwrap(), "{bad");
}

#[test]
fn status_is_read_only_and_the_stdio_bridge_leaves_a_detached_session_leader() {
    let env = Env::sandboxed();
    let status =
        || serde_json::from_str::<Value>(&ok(env.ccm(&["daemon", "status", "--json"]))).unwrap();
    assert_eq!(status()["running"], false);
    assert!(!env.path("run/daemon.sock").exists());
    let mut child = env
        .ccm(&["_bridge"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().flush().unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success() && output.stdout.is_empty());
    let report = status();
    assert_eq!(report["running"], true);
    assert_eq!(report["host_count"], 0);
    let pid = report["pid"].as_i64().unwrap() as i32;
    // SAFETY: getsid only inspects the test's private daemon.
    assert_eq!(unsafe { libc::getsid(pid) }, pid);
    assert_eq!(report["socket"], json!(env.path("run/daemon.sock")));
    #[cfg(target_os = "macos")]
    for verb in ["install", "uninstall"] {
        assert!(ok(env.ccm(&["daemon", verb])).contains("on demand"));
        assert!(!env.path("home/.config/systemd").exists());
    }
}

#[test]
fn client_and_daemon_refuse_insecure_runtime_dirs_before_writing_state() {
    let env = Env::sandboxed();
    let real = env.path("home/private");
    fs::create_dir(&real).unwrap();
    let run = env.path("run");
    symlink(&real, &run).unwrap();
    for link in [true, false] {
        if !link {
            fs::remove_file(&run).unwrap();
            fs::create_dir(&run).unwrap();
            fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).unwrap();
        }
        for args in [
            &["_attach"][..],
            &["daemon", "status"],
            &["_daemon", "--persist"],
        ] {
            let out = env.run(args);
            assert!(!out.status.success(), "{args:?}");
            assert!(!env.path("state/live.json").exists());
            assert!(!env.path("run/daemon.sock").exists());
        }
    }
}
