use super::*;
use crate::registry::{testkit, RegistryStore};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
};

fn run(home: &Path, client: Client, path: &str, event: &str, reply: &str) -> Value {
    let command = hook_with(client, Extractor::Python);
    let mut child = Command::new("/bin/sh")
        .args(["-c", command["command"].as_str().unwrap()])
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("PATH", path)
        .env("REPLY", reply)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(event.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    if matches!(client, Client::Claude) && output.stdout.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

#[test]
fn linux_hooks_validate_replies_and_scope_outages_by_top_level_cwd() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let store = RegistryStore::new(home.join("config"));
    let space = testkit::space(&store, "dev", &home.join("dev")).unwrap();
    let reg = store.load().unwrap();
    let inside = json!({"toolCall":{"args":{"cwd":home}},"cwd":space.root}).to_string();
    let outside = json!({"cwd":home,"tool_input":{"cwd":space.root}}).to_string();
    for (client, dir) in [(Client::Agy, ".gemini/config"), (Client::Claude, ".claude")] {
        let dir = home.join(dir);
        fs::create_dir_all(&dir).unwrap();
        let roots = roots_with(client, &reg, Extractor::Python);
        fs::write(dir.join("ccm-roots.sh"), roots).unwrap();
        fs::write(
            dir.join("ccm-guard.sh"),
            r#"[ -n "$REPLY" ] || exit 1
printf '%s\n' "$REPLY""#,
        )
        .unwrap();
        let call = |event: &str, reply: &str| run(&home, client, "/usr/bin:/bin", event, reply);
        let deny: Value = serde_json::from_str(&client.response(Some(OUTAGE))).unwrap();
        assert_eq!(call(&inside, ""), deny);
        assert_eq!(
            call(&outside, ""),
            if matches!(client, Client::Agy) {
                json!({"decision":"allow"})
            } else {
                Value::Null
            }
        );
        for invalid in [
            "{",
            "[]",
            r#"{"cwd":""}"#,
            r#"{"cwd":1}"#,
            r#"{"args":{"cwd":"/"}}"#,
        ] {
            assert_eq!(call(invalid, ""), deny, "{invalid}");
        }
        if matches!(client, Client::Agy) {
            for valid in [
                json!({"decision":"allow"}),
                json!({"decision":"deny","reason":"protected"}),
            ] {
                assert_eq!(call(&inside, &valid.to_string()), valid);
            }
            for invalid in [
                r#"{"decision":"allow""#,
                r#"{"args":{"decision":"allow"}}"#,
                r#"{"decision":["allow"]}"#,
            ] {
                assert_eq!(call(&inside, invalid), deny);
            }
        }
        let empty_path = home.to_str().unwrap();
        assert_eq!(
            run(&home, client, empty_path, &outside, ""),
            deny,
            "the roots fallback must deny when it cannot extract cwd"
        );
        if matches!(client, Client::Agy) {
            assert_eq!(
                run(
                    &home,
                    client,
                    empty_path,
                    &outside,
                    r#"{"decision":"allow"}"#
                ),
                deny,
                "Agy must deny when it cannot validate a reply"
            );
        }
    }
}

#[test]
fn linux_does_not_accept_output_from_a_failed_parser() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let bin = home.join("python3");
    fs::write(&bin, "#!/bin/sh\necho allow\nexit 1\n").unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
    let config = home.join(".gemini/config");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("ccm-guard.sh"),
        r#"echo '{"decision":"allow"}'"#,
    )
    .unwrap();
    let reply = run(
        home,
        Client::Agy,
        home.to_str().unwrap(),
        "{}",
        r#"{"decision":"allow"}"#,
    );
    assert_eq!(reply["decision"], "deny");
}
