//! L3: the compiled `ccm` binary end to end, in an environment it shares with nothing (cleared, every root and the
//! daemon's dirs in a temp dir), its `claude` a stand-in on PATH (`stand_in_claude.py`). Real argument parsing,
//! prompts from an argument, stdin and `--file`, the `--json` contracts, exit codes 0/1/2/3/64/124, the daemon `ccm`
//! starts itself (`ccm _daemon`) and the journal `ls` reads when none runs.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod batch;
mod archive;
mod contract;
mod fork;
mod listing;
mod management;
mod parent;
mod reload;
mod walk;

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use claude_code_manager_orch::protocol::Response;

pub struct Env {
    pub dir: tempfile::TempDir,
}

impl Env {
    pub fn sandboxed() -> Env {
        let dir = tempfile::tempdir().unwrap();
        for sub in ["home", "claude", "codex", "agyhome", "work", "bin"] {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap();
        }
        let claude = dir.path().join("bin/claude");
        let script = format!(
            "#!/usr/bin/python3 -I\n{}",
            include_str!("stand_in_claude.py")
        );
        std::fs::write(&claude, script).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        Env { dir }
    }

    pub fn runtime(&self){
        claude_code_manager_orch::OrchConfig::in_dir(self.dir.path()).prepare_runtime().unwrap();
    }

    pub fn path(&self, sub: &str) -> PathBuf {
        self.dir.path().join(sub)
    }

    pub fn work(&self) -> String {
        self.path("work")
            .canonicalize()
            .unwrap()
            .display()
            .to_string()
    }

    /// `ccm` with `args`, in a cleared environment naming only this env's folders.
    pub fn ccm(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ccm"));
        command
            .args(args)
            .env_clear()
            .current_dir(self.path("work"));
        let p = |sub: &str| self.path(sub).display().to_string();
        command
            .env("PATH", format!("{}:/usr/bin:/bin", p("bin")))
            .env("HOME", p("home"));
        command
            .env("CCM_ORCH_RUNTIME_DIR", p("run"))
            .env("CCM_ORCH_STATE_DIR", p("state"));
        command
            .env("CLAUDE_CODE_MANAGER_CONFIG_DIR", p("config"))
            .env("CLAUDE_CONFIG_DIR", p("claude"));
        command
            .env("CODEX_HOME", p("codex"))
            .env("CCM_OPENCODE_HOME", p("opencode"))
            .env("CCM_AGY_HOME", p("agyhome"));
        command
    }

    pub fn run(&self, args: &[&str]) -> Output {
        self.ccm(args).stdin(Stdio::null()).output().unwrap()
    }

    pub fn run_with_stdin(&self, args: &[&str], stdin: &str) -> Output {
        let mut child = self
            .ccm(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    /// `ccm <args> --json`'s one response line.
    pub fn json(&self, args: &[&str]) -> (i32, Response) {
        let mut all: Vec<&str> = args.to_vec();
        all.push("--json");
        let out = self.run(&all);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let line = stdout.lines().next().unwrap_or_else(|| {
            panic!(
                "no JSON from {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            )
        });
        (
            out.status.code().unwrap(),
            serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")),
        )
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        if std::fs::read_dir(self.path("run/shims")).is_ok_and(|entries| {
            entries.flatten().any(|e| e.path().extension().is_some_and(|ext| ext == "sock"))
        }) {
            self.run(&["session", "close", "--all"]);
        }
        let index =
            claude_code_manager_orch::journal::Journal::new(&self.path("state")).read_index();
        match i32::try_from(index.pid) {
            // SAFETY: kill(2) on the daemon this test's `ccm` started; it reads no memory of ours.
            Ok(pid) if pid > 0 => unsafe {
                libc::kill(pid, libc::SIGKILL);
            },
            _ => {}
        }
    }
}

pub fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}
