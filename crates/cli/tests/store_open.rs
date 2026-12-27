//! `ccm` processes started at once on a store that is not there yet, or was just dropped, all open it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::{Command, Output};

fn ccm(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ccm"));
    c.env("CLAUDE_CODE_MANAGER_CONFIG_DIR", dir.join("config"));
    c.arg("--root").arg(dir.join("claude"));
    c.arg("--agy-root").arg(dir.join("agy"));
    c.arg("--codex-root").arg(dir.join("codex"));
    c.arg("--cache-dir").arg(dir.join("cache"));
    c.args(args);
    c
}

#[test]
fn commands_started_at_once_on_a_fresh_or_dropped_store_all_open_it() {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("ccm-store-open-{}-{stamp}", std::process::id()));
    for root in ["claude/projects", "agy", "codex"] {
        std::fs::create_dir_all(dir.join(root)).unwrap();
    }
    for round in 0..6 {
        match round % 3 {
            0 => drop(std::fs::remove_dir_all(dir.join("cache"))),
            1 => assert!(ccm(&dir, &["sessions", "cache", "--drop"]).status().unwrap().success()),
            _ => {}
        }
        let started: Vec<_> = (0..8).map(|_| ccm(&dir, &["sessions", "cache"]).output_on_thread()).collect();
        for (i, out) in started.into_iter().map(|t| t.join().unwrap()).enumerate() {
            assert!(out.status.success(), "round {round}, command {i}: {}", String::from_utf8_lossy(&out.stderr));
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

trait OnThread {
    fn output_on_thread(self) -> std::thread::JoinHandle<Output>;
}

impl OnThread for Command {
    fn output_on_thread(mut self) -> std::thread::JoinHandle<Output> {
        std::thread::spawn(move || self.output().unwrap())
    }
}
