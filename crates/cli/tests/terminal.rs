//! A session's text cannot drive the terminal `ccm` prints it on, while a pipe gets it unchanged.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs::File;
use std::io::Read;
use std::os::fd::FromRawFd;
use std::path::Path;
use std::process::{Command, Stdio};

const ID: &str = "11111111-2222-4333-8444-555555555555";
/// Sets the clipboard, then the title, then starts a sequence it never ends.
const ESCAPES: &str = "\x1b]52;c;cHJvYmU=\x07\x1b]0;probe\x07\x1b]0;open";

fn ccm(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ccm"));
    command.arg("--root").arg(root.join("claude")).arg("--cache-dir").arg(root.join("cache")).args(args);
    command.env_clear().env("HOME", root).stdin(Stdio::null());
    command
}

/// Everything `command` writes to a terminal on both its outputs.
fn on_terminal(mut command: Command) -> Vec<u8> {
    let (mut ours, mut theirs) = (0, 0);
    let null = std::ptr::null_mut();
    // SAFETY: both descriptors are valid out-pointers, and each is owned by exactly one File below.
    let (mut ours, theirs) = unsafe {
        assert_eq!(libc::openpty(&mut ours, &mut theirs, null, null.cast(), null.cast()), 0);
        libc::fcntl(ours, libc::F_SETFD, libc::FD_CLOEXEC);
        (File::from_raw_fd(ours), File::from_raw_fd(theirs))
    };
    let mut child = command.stdout(theirs.try_clone().unwrap()).stderr(theirs).spawn().unwrap();
    drop(command);
    let mut seen = Vec::new();
    // Linux ends a closed terminal with EIO instead of an empty read.
    let _ = ours.read_to_end(&mut seen);
    child.wait().unwrap();
    seen
}

#[test]
fn text_from_a_session_reaches_a_terminal_without_control_characters() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("claude/projects/-work");
    std::fs::create_dir_all(&project).unwrap();
    let row = |n: u8, kind: &str, message: serde_json::Value| {
        let uuid = |n: u8| format!("a0000000-0000-4000-8000-00000000000{n}");
        let parent = (n > 1).then(|| uuid(n - 1));
        serde_json::json!({"type":kind,"uuid":uuid(n),"parentUuid":parent,"sessionId":ID,"timestamp":format!("2026-12-25T01:00:0{n}Z"),"cwd":"/work","message":message})
    };
    let prompt = serde_json::json!({"role":"user","content":format!("go {ESCAPES}")});
    let reply = serde_json::json!({"id":"m","role":"assistant","model":"x","stop_reason":"end_turn","content":[{"type":"text","text":format!("reply {ESCAPES}")}]});
    let lines = format!("{}\n{}\n", row(1, "user", prompt), row(2, "assistant", reply));
    std::fs::write(project.join(format!("{ID}.jsonl")), lines).unwrap();

    for args in [
        &["session", "read", ID][..],
        &["session", "outline", ID],
        &["session", "read", ID, "--tail"],
        &["sessions", "list"],
        &["sessions", "prompts"],
        &["sessions", "find", "reply"],
        &["session", "read", "\x1b]0;missing\x07"],
    ] {
        let seen = on_terminal(ccm(dir.path(), args));
        let text = String::from_utf8(seen).unwrap();
        let controls: Vec<_> = text.chars().filter(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')).collect();
        assert!(!text.is_empty() && controls.is_empty(), "{args:?} {controls:?}: {text:?}");
        assert!(args.contains(&"list") || text.contains("]0;"), "the text itself stays: {args:?} {text:?}");
    }
    let piped = ccm(dir.path(), &["session", "read", ID]).output().unwrap();
    assert!(String::from_utf8(piped.stdout).unwrap().contains(ESCAPES));
}
