//! The installed `opencode` for tests that run it: on folders and a port of its own, with a scripted model for its one vendor.
//! Nothing but the user ends a service, so whatever runs on these folders is ended here.

use std::io::{self, Read};
use std::net::{Ipv4Addr, TcpListener};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};

use super::http::ask;
use super::model::ScriptedModel;
use super::service::FakeService;
use super::{home, state_file};
use crate::process::{arguments, holding, process_alive};
use crate::registry::git::quoted;
use crate::store::opencode::{is_cli, registered, Home, Registered};

/// How long an `opencode` may tidy up after a SIGTERM. A second one has it leave the rest, and end within the same time.
const TIDIES: Duration = Duration::from_secs(5);

/// It never replaces itself with a newer one. Nor does it watch files, as in OpenCode's own tests: each watch waits for macOS's
/// one file event daemon, for seconds while other tests keep that busy.
const ALWAYS: &str = "OPENCODE_DISABLE_AUTOUPDATE=1 OPENCODE_DISABLE_FILEWATCHER=1";
/// The scripted model is then the only one there is.
const NO_VENDORS: &str = "OPENCODE_DISABLE_MODELS_FETCH=1 OPENCODE_DISABLE_FREE_MODELS=1";

pub struct Installed {
    pub home: Home,
    /// None on OpenCode's own vendors.
    pub model: Option<ScriptedModel>,
    dir: PathBuf,
    program: PathBuf,
    launcher: PathBuf,
}

impl Installed {
    /// `program` on the folders of `dir` ([`HOME_VAR`](super::HOME_VAR)'s), which runs as `opencode` in the folder `bin`: the
    /// first of the PATH that ccm looks it up on. `scripted` has the scripted model for its one vendor and these settings
    /// beside; without, it has OpenCode's own vendors.
    pub fn new(program: &Path, dir: &Path, bin: &Path, scripted: Option<&Value>) -> io::Result<Installed> {
        let home = home(dir);
        for folder in [&home.data, &home.state, &home.config, &dir.join("home")] {
            std::fs::create_dir_all(folder)?;
        }
        let model = scripted.map(|_| ScriptedModel::start()).transpose()?;
        let mut settings = model.as_ref().map_or_else(|| json!({}), ScriptedModel::config);
        for (key, value) in scripted.and_then(Value::as_object).into_iter().flatten() {
            settings[key] = value.clone();
        }
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?.port();
        std::fs::write(home.config.join("service.json"), json!({ "port": port }).to_string())?;
        std::fs::write(home.config.join("opencode.json"), settings.to_string())?;
        let launcher = bin.join("opencode");
        let installed = Installed { home, model, dir: dir.to_path_buf(), program: program.to_path_buf(), launcher };
        installed.launch_with("")?;
        Ok(installed)
    }

    /// Writes the launcher. ccm hands on the user's own HOME, and the folders it has no use for it leaves unnamed, so both are
    /// replaced. `more` is for the program too.
    fn launch_with(&self, more: &str) -> io::Result<()> {
        let at = |folder: &str| quoted(self.dir.join(folder).display());
        let vendors = if self.model.is_some() { NO_VENDORS } else { "" };
        let text = format!(
            "#!/bin/sh\nexport HOME={} XDG_CONFIG_HOME={} XDG_CACHE_HOME={} {ALWAYS} {vendors} {more}\nexec {} \"$@\"\n",
            at("home"),
            at("config"),
            at("cache"),
            quoted(self.program.display())
        );
        std::fs::write(&self.launcher, text)?;
        std::fs::set_permissions(&self.launcher, std::fs::Permissions::from_mode(0o755))
    }

    /// `opencode` as the user runs it in a terminal beside ccm.
    pub fn terminal(&self, folder: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(&self.launcher);
        command.args(args).current_dir(folder).stdin(Stdio::null()).env_clear();
        command.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin").env("TERM", "dumb");
        command.env("XDG_DATA_HOME", self.dir.join("data")).env("XDG_STATE_HOME", self.dir.join("state"));
        command
    }

    /// `opencode service <verb>` in a terminal.
    pub fn service(&self, verb: &str) {
        let out = self.terminal(&self.dir, &["service", verb]).output().unwrap();
        assert!(out.status.success(), "opencode service {verb}: {out:?}");
    }

    /// The service that is up.
    pub fn registered(&self) -> Option<Registered> {
        registered(&self.home).unwrap()
    }

    /// The process of the service that is up.
    pub fn pid(&self) -> i32 {
        self.registered().expect("a service runs").pid
    }

    /// Another client's request: the status, and what the answer has for `data`.
    pub fn ask(&self, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let (to, authorization) = self.address();
        let body = if body.is_null() { String::new() } else { body.to_string() };
        let mut answer = ask(to, &authorization, method, path, body.as_bytes()).unwrap();
        let mut said = Vec::new();
        answer.body.read_to_end(&mut said).unwrap();
        (answer.status, serde_json::from_slice::<Value>(&said).unwrap_or_default()["data"].take())
    }

    fn address(&self) -> (std::net::SocketAddr, String) {
        let service = self.registered().expect("a service runs");
        let to = service.url.trim_end_matches('/').rsplit('/').next().and_then(|to| to.parse().ok());
        let sign = format!("opencode:{}", service.password.unwrap_or_default());
        (to.unwrap_or_else(|| panic!("no address: {}", service.url)), format!("Basic {}", STANDARD.encode(sign)))
    }

    /// The service dies as in a crash, which leaves its state file.
    pub fn crash(&self) {
        let pid = self.pid();
        signal(pid, libc::SIGKILL);
        assert!(until(TIDIES, || !process_alive(pid)), "{pid} outlives a SIGKILL");
    }

    /// Starts the service and stands between it and ccm, so that the connection of a running one can be cut.
    pub fn behind_a_tee(&self) -> FakeService {
        let state = self.dir.join("own-state");
        std::fs::create_dir_all(&state).unwrap();
        self.launch_with(&format!("XDG_STATE_HOME={}", quoted(state.display()))).unwrap();
        self.service("start");
        std::fs::copy(state.join("opencode/service.json"), state_file(&self.home)).unwrap();
        let (to, authorization) = self.address();
        FakeService::tee(to, &authorization, &self.dir, &self.dir.join("tee.jsonl")).unwrap()
    }

    /// The `opencode` processes at work on these folders. A service whose state file is gone may still run, and a private
    /// server never has one, so it is asked who has the database open.
    fn running(&self) -> Vec<i32> {
        let own = |pid: &i32| arguments(*pid).first().is_some_and(|program| is_opencode(program));
        let mut pids = holding(&self.home.db);
        pids.extend(registered(&self.home).ok().flatten().map(|service| service.pid));
        pids.retain(own);
        pids.sort_unstable();
        pids.dedup();
        pids
    }

    /// Ends every `opencode` on these folders, each SIGTERM within `limit`. An error names those that had to be killed.
    fn end(&self, limit: Duration) -> Result<(), String> {
        for _ in 0..2 {
            self.running().into_iter().for_each(|pid| signal(pid, libc::SIGTERM));
            if until(limit, || self.running().is_empty()) {
                return Ok(());
            }
        }
        let left = self.running();
        let named: Vec<String> = left.iter().map(|pid| format!("{pid} {}", arguments(*pid).join(" "))).collect();
        left.into_iter().for_each(|pid| signal(pid, libc::SIGKILL));
        Err(format!("still ran {limit:?} after a second SIGTERM, on {}: {named:?}", self.dir.display()))
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        let ended = self.end(TIDIES);
        if !std::thread::panicking() {
            assert_eq!(ended, Ok(()));
        }
    }
}

fn is_opencode(program: &str) -> bool {
    Path::new(program).file_name().and_then(|name| name.to_str()).is_some_and(is_cli)
}

fn signal(pid: i32, signal: i32) {
    // SAFETY: kill(2) only sends a signal, to a process that is at work on a test's own folders.
    unsafe { libc::kill(pid, signal) };
}

fn until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    while !done() {
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

#[cfg(test)]
mod tests;
