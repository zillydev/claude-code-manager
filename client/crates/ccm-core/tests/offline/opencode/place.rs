//! A home of its own with a script for `opencode`, a script for the user's shell and a loopback server for the service.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;

use ccm_core::driver::DriverSpec;
use claude_code_manager_core::store::opencode::testkit::Store as Database;
use serde_json::{Value, json};

use super::played::{fixture, lists};
use super::rig::spec;
use crate::http::{Asked, Server};

pub struct Place {
    _dir: tempfile::TempDir,
    pub root: PathBuf,
    pub db: Database,
    /// What the user's interactive login shell and the login profile alone export, as shell statements.
    pub shell: PathBuf,
}

/// What a running service says of itself.
pub fn info(pid: u32, version: &str) -> (u16, String) {
    (200, json!({"pid": pid, "version": version}).to_string())
}

fn script(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

impl Place {
    /// `opencode` here fails any test that did not say what it does.
    pub fn new() -> Place {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for folder in ["home", "work", "bin"] {
            std::fs::create_dir(root.join(folder)).unwrap();
        }
        let place = Place { db: Database::at(&root), shell: root.join("bin/shell"), root, _dir: dir };
        place.opencode("echo 'the test starts no service' >&2; exit 1");
        place.profile("");
        place
    }

    /// What `opencode` does once it has noted its arguments, its folder and its environment.
    pub fn opencode(&self, body: &str) {
        let log = self.root.join("log");
        script(&self.root.join("bin/opencode"), &format!("{{ echo \"$PWD $*\"; /usr/bin/env; echo; }} >> '{}'\n{body}", log.display()));
    }

    /// `opencode service start` that has the service this process plays register itself.
    pub fn starts(&self, url: &str) {
        let next = self.root.join("next.json");
        std::fs::write(&next, registration("started", url, std::process::id(), "2.6.7").to_string()).unwrap();
        self.opencode(&format!("mkdir -p \"$XDG_STATE_HOME/opencode\"; cp '{}' \"$XDG_STATE_HOME/opencode/service.json\"", next.display()));
    }

    /// What the user's shell runs before a command, whichever flags it gets.
    pub fn profile(&self, exports: &str) {
        script(&self.shell, &format!("{exports}\nfor last; do :; done\neval \"$last\""));
    }

    /// Each run of `opencode`: its folder and arguments, then its environment.
    pub fn runs(&self) -> Vec<Vec<String>> {
        let log = std::fs::read_to_string(self.root.join("log")).unwrap_or_default();
        log.split("\n\n").filter(|run| !run.trim().is_empty()).map(|run| run.lines().map(str::to_owned).collect()).collect()
    }

    pub fn spec(&self) -> DriverSpec {
        let at = |name: &str| self.root.join(name).display().to_string();
        let env = [("HOME", at("home")), ("SHELL", self.shell.display().to_string())];
        let folders = [("XDG_DATA_HOME", at("data")), ("XDG_STATE_HOME", at("state")), ("XDG_CONFIG_HOME", at("config"))];
        let own = ["CCM_OPENCODE_HOME", "OPENCODE_DB", "OPENCODE_CONFIG_DIR"].map(str::to_owned).to_vec();
        DriverSpec {
            cwd: self.root.join("work"),
            program: self.root.join("bin/opencode"),
            env: env.into_iter().chain(folders).map(|(k, v)| (k.to_owned(), v)).collect(),
            env_remove: own,
            ..spec(true)
        }
    }

    pub fn state_file(&self) -> PathBuf {
        self.db.home.state.join("service.json")
    }

    pub fn register(&self, url: &str, pid: u32, version: &str) {
        std::fs::write(self.state_file(), registration("one", url, pid, version).to_string()).unwrap();
    }

    /// A service in this process whose answers beside `/api/info` are `answer`'s, by the method and path asked for.
    pub fn serve(&self, answer: impl Fn(&Asked) -> (u16, Value) + Send + 'static) -> mpsc::Receiver<Asked> {
        let (url, asked) = Server::answering(move |asked| {
            if asked.line() == "GET /api/info" {
                return info(std::process::id(), "2.6.7");
            }
            let (status, body) = answer(asked);
            (status, if body.is_null() { String::new() } else { body.to_string() })
        });
        self.register(&url, std::process::id(), "2.6.7");
        asked
    }

    /// `serve` with the lists of a recorded folder and nothing else.
    pub fn lists(&self) {
        let lists = lists(&fixture("open"));
        self.serve(move |asked| {
            let path = asked.line().trim_start_matches("GET ").split('?').next().unwrap();
            lists.get(path).map_or((404, Value::Null), |body| (200, body.clone()))
        });
    }

    /// Records a turn of `session` as unfinished that began at `busy`.
    pub fn unfinished(&self, session: &str, busy: i64) {
        self.db.begin(session, "/w", 1000);
        let sql = "update session_v2 set time_busy = ?1, time_suspended = ?1 where id = ?2";
        self.db.writer.execute(sql, rusqlite::params![busy, session]).unwrap();
    }

    /// A program run as `opencode <name>` that has the database open, or whose `serve --stdio` child has.
    pub fn program(&self, name: &str, child: bool) -> Program {
        self.program_at("/opt/bin/opencode", name, child.then_some("opencode"))
    }

    /// One whose command line opens with `path`; `child` is what the private server it runs is called.
    pub fn program_at(&self, path: &str, name: &str, child: Option<&str>) -> Program {
        let hold = format!("exec 3<'{}'; echo up; read _", self.db.home.db.display());
        std::fs::write(self.root.join("work/serve"), &hold).unwrap();
        // Not the last command, so that no shell becomes its child.
        let private = |called: &str| format!("(true; exec /bin/bash -c 'exec -a {called} /bin/sh serve --stdio'); true");
        let body = child.map_or(hold, private);
        std::fs::write(self.root.join("work").join(name), body).unwrap();
        let mut program = Command::new("/bin/sh");
        program.arg0(path).arg(name).current_dir(self.root.join("work")).process_group(0);
        let mut child = program.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut up = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(child.stdout.take().unwrap()), &mut up).unwrap();
        assert_eq!(up, "up\n");
        Program(child)
    }
}

fn registration(id: &str, url: &str, pid: u32, version: &str) -> Value {
    json!({"id": id, "url": url, "password": "s3cret", "pid": pid, "version": version})
}

/// A running program; its children go with it.
pub struct Program(Child);

impl Program {
    pub fn pid(&self) -> u32 {
        self.0.id()
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let group = format!("-{}", self.0.id());
        Command::new("/bin/kill").args(["-KILL", "--", &group]).status().unwrap();
        self.0.wait().unwrap();
    }
}
