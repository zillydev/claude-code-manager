//! `ccm-replay` as the CLI a driver, host or backend runs: a recorded trace's path, a FIFO hold and its release, a
//! `/bin/sh` wrapper where only a program path can be given, and the stdin lines `--log` kept.

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::NEVER;

pub const REPLAY: &str = env!("CARGO_BIN_EXE_ccm-replay");

/// `tests/fixtures/claude-wire/<name>.jsonl`.
pub fn claude_trace(name: &str) -> String {
    format!("{}/tests/fixtures/claude-wire/{name}.jsonl", env!("CARGO_MANIFEST_DIR"))
}

/// `tests/fixtures/agy-wire/<name>.jsonl`.
pub fn agy_trace(name: &str) -> String {
    format!("{}/tests/fixtures/agy-wire/{name}.jsonl", env!("CARGO_MANIFEST_DIR"))
}

/// `tests/fixtures/codex-wire/<name>.jsonl`.
pub fn codex_trace(name: &str) -> String {
    format!("{}/tests/fixtures/codex-wire/{name}.jsonl", env!("CARGO_MANIFEST_DIR"))
}

/// A `/bin/sh` `codex app-server` at `at` playing `trace` in order: each line the client wrote is read (its content
/// unchecked) and kept in `<at>.stdin`, each line Codex wrote is printed, and it then waits for stdin's end. Its argv goes
/// to `<at>.argv` and its `CODEX_HOME` to `<at>.home`.
pub fn codex_stand_in(at: &Path, trace: &str) -> PathBuf {
    codex_stand_in_acting(at, trace, &[], "")
}

/// `codex_stand_in` over `trace` with each recorded id in `swaps` replaced by the test's own, running the shell `act`
/// right before it answers the client's call (the reply to request id 2), as Codex moves or writes a rollout then.
pub fn codex_stand_in_acting(at: &Path, trace: &str, swaps: &[(&str, &str)], act: &str) -> PathBuf {
    let mut text = std::fs::read_to_string(trace).unwrap_or_else(|e| panic!("{trace}: {e}"));
    for (recorded, live) in swaps {
        text = text.replace(recorded, live);
    }
    let mut body = format!("echo \"$@\" > '{0}.argv'\necho \"$CODEX_HOME\" > '{0}.home'\n", at.display());
    for line in text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap_or_else(|e| panic!("{trace}: {e}"))) {
        match line["dir"].as_str() {
            Some("out") => body.push_str(&format!("IFS= read -r line || exit 0\nprintf '%s\\n' \"$line\" >> '{}.stdin'\n", at.display())),
            _ => {
                let msg = &line["msg"];
                if msg["id"] == 2 && msg.get("method").is_none() {
                    body.push_str(act);
                    body.push('\n');
                }
                body.push_str(&format!("cat <<'LINE'\n{msg}\nLINE\n"));
            }
        }
    }
    body.push_str("cat > /dev/null");
    script(at, &body)
}

/// The lines a `codex_stand_in` at `at` read, as JSON.
pub fn codex_heard(at: &Path) -> Vec<Value> {
    let kept = std::fs::read_to_string(format!("{}.stdin", at.display())).unwrap_or_default();
    kept.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect()
}

/// The output `agy models` gave on agy 1.5.23.
pub fn agy_models() -> String {
    format!("{}/tests/fixtures/agy-wire/models-1.5.23.txt", env!("CARGO_MANIFEST_DIR"))
}

pub fn path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// A FIFO for one hold in `dir`.
pub fn fifo(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    let made = std::process::Command::new("mkfifo").arg(&path).status().unwrap_or_else(|e| panic!("mkfifo: {e}"));
    assert!(made.success());
    path
}

/// `--hold-before MATCH --release FIFO`.
pub fn hold(at: &str, fifo: &Path) -> Vec<String> {
    vec!["--hold-before".into(), at.into(), "--release".into(), path(fifo)]
}

/// A replay waiting at a hold; dropping this writes the byte that releases it. A replay that left the hold another way
/// has closed the FIFO, and the write fails unread.
pub struct Release(std::fs::File);

impl Drop for Release {
    fn drop(&mut self) {
        drop(self.0.write_all(b"\n"));
    }
}

/// Waits until the replay waits at the hold `fifo` releases: a non-blocking open fails (ENXIO) until it does, so a
/// replay that never gets there leaves no thread behind.
pub fn at_hold(fifo: &Path) -> Release {
    let mut writer = None;
    let open = || std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(fifo);
    let reached = ccm_core::timing::poll_until(NEVER, || {
        writer = open().ok();
        writer.is_some()
    });
    match writer {
        Some(writer) if reached => Release(writer),
        _ => panic!("the replay never reached its hold at {}", fifo.display()),
    }
}

/// An executable `/bin/sh` script at `at` running `body`.
pub fn script(at: &Path, body: &str) -> PathBuf {
    std::fs::write(at, format!("#!/bin/sh\n{body}\n")).unwrap_or_else(|e| panic!("{}: {e}", at.display()));
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|e| panic!("{e}"));
    at.to_path_buf()
}

/// A script at `at` replaying `trace` with `flags` ahead of the arguments the driver gives it.
pub fn replay_script(at: &Path, trace: &str, flags: &[String]) -> PathBuf {
    let args: String = std::iter::once(trace.to_owned()).chain(flags.iter().cloned()).map(|a| format!(" '{a}'")).collect();
    script(at, &format!("exec '{REPLAY}'{args} \"$@\""))
}

/// Every line `--log` kept so far, as JSON.
pub fn logged(log: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect()
}

/// The logged lines once one of them is a line `done` accepts: the replay logs a line before it acts on it, so every
/// line written ahead of that one is there too.
pub fn logged_until(log: &Path, what: &str, done: impl Fn(&Value) -> bool) -> Vec<Value> {
    let mut lines = Vec::new();
    let found = ccm_core::timing::poll_until(NEVER, || {
        lines = logged(log);
        lines.iter().any(&done)
    });
    assert!(found, "no {what} in {}: {lines:#?}", log.display());
    lines
}

/// A logged control request of `subtype`.
pub fn asked(line: &Value, subtype: &str) -> bool {
    line["type"] == "control_request" && line["request"]["subtype"] == subtype
}
