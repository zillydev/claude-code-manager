//! OpenCode's background service: how it is found, when ccm may start it and with what. The service is the user's own,
//! so it gets the environment their terminal would give it, and nothing here ever stops it.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;

use ccm_domain::machines::queue::at_least;
use claude_code_manager_core::process::{arguments, holding, parent_pid, sandboxed, started_ms};
use claude_code_manager_core::store::opencode::{BUNDLED, LOGIN_VARS, Registered, is_cli, registered, unfinished};
use serde_json::Value;

use super::whose::{Whose, whose};
use super::{HOME_VAR, Home, NO_HOME};
use crate::claude::SKIP_PERMISSIONS_ENV;
use crate::driver::{DriverError, DriverSpec};
use crate::http::{self, Abort, Endpoint, Method};
use crate::login_shell;
use crate::process::{AskError, Heard, ask_once};
use crate::real::scrubbed;
use crate::service_driver::{Holder, NoService, Reach, Reached};
use crate::session_lock::{LockDir, SessionLock};
use crate::timing;
use crate::transport::ssh::quote;
use crate::util::thread;

const SANDBOXED: &str = "ccm's daemon runs inside a sandbox, and the service would keep that sandbox for your own sessions. \
                         Restart it outside: ccm daemon reload";

/// What ccm hands on to neither the service nor a session's commands, beside every CLI's markers (`scrubbed`): what one
/// `opencode` tells the next, and Claude's bypass.
pub(super) const ENV_REMOVE: [&str; 7] = [
    SKIP_PERMISSIONS_ENV,
    "OPENCODE_CONFIG_CONTENT",
    "OPENCODE_CONFIG",
    "OPENCODE_PASSWORD",
    "OPENCODE_SERVER_PASSWORD",
    "AGENT",
    "AI_AGENT",
];

/// The service of the `opencode` a spec names.
#[derive(Clone)]
pub struct Service {
    program: PathBuf,
    args: Vec<String>,
    /// What this process would start the program with.
    own: BTreeMap<String, String>,
    pub(super) home: Home,
}

enum Look {
    Ready(Reached),
    /// It answers that it is on its way up or down.
    Unsettled,
    Absent,
    /// ccm can't use it, and why.
    Unusable(String),
}

/// OpenCode's folders in the environment `env`.
fn home_in(env: &BTreeMap<String, String>) -> Option<Home> {
    Home::from_vars(|key| env.get(key).map(OsString::from), env.get("HOME").map(Path::new)).ok().flatten()
}

impl Service {
    pub fn of(spec: &DriverSpec) -> Result<Service, DriverError> {
        let own = spec.environment(&[]);
        let home = home_in(&own).ok_or_else(|| DriverError::Refused(NO_HOME.into()))?;
        Ok(Service { program: spec.program.clone(), args: spec.program_args.clone(), own, home })
    }

    /// The service of `home`, for one who only asks it: nothing says how to start it.
    pub(super) fn at(home: &Home) -> Service {
        Service { program: PathBuf::new(), args: Vec::new(), own: BTreeMap::new(), home: home.clone() }
    }

    /// Asks the service the state file names, which must say that it is that one.
    fn look(&self, abort: &Abort) -> Look {
        // Only one whose process lives and is older than the file: the password would go to whatever holds the port now.
        let Ok(Some(file)) = registered(&self.home) else { return Look::Absent };
        let Registered { id, url, password, pid, version } = file;
        let at = match Endpoint::new(&url, password.as_deref().unwrap_or_default()) {
            Ok(at) => at,
            Err(why) => return Look::Unusable(format!("ccm can't reach OpenCode's background service: {why}")),
        };
        let Ok((status, body)) = http::call(&at, Method::Get, "/api/info", None, timing::SERVICE_PROBE, abort) else { return Look::Absent };
        let said: Value = serde_json::from_slice(&body).unwrap_or_default();
        let runs = said["version"].as_str().unwrap_or_default();
        if said["pid"].as_i64() != Some(pid.into()) || version.is_some_and(|v| v != runs) {
            return Look::Absent;
        }
        match status {
            200 if at_least(runs, (2, 6)) => Look::Ready(Reached { at, instance: id, version: runs.to_owned() }),
            200 => Look::Unusable(format!("OpenCode 2.6 or later is needed; its service runs {runs}.")),
            503 => Look::Unsettled,
            _ => Look::Absent,
        }
    }

    /// Starts the service, unless another ccm process is at it already, and waits until it answers.
    fn start(&self, abort: &Abort) -> Result<Reached, NoService> {
        if self.is_disabled() {
            return Err(NoService::Refused(format!(
                "OpenCode's background service is switched off, and ccm chats only through it. \
                 Switch it on with: {} service set disabled false",
                command(&self.program)
            )));
        }
        if sandboxed() {
            return Err(NoService::Refused(SANDBOXED.into()));
        }
        let mut run: Option<mpsc::Receiver<Result<(), String>>> = None;
        let mut failed = None;
        let mut came = Err(NoService::Refused(format!("OpenCode's background service did not start within {:?}", timing::SERVICE_START)));
        timing::poll_every(timing::SERVICE_START, timing::SERVICE_STARTING, || {
            if abort.aborted() {
                came = Err(NoService::NotRunning);
                return true;
            }
            // Before the look, so that the service of a start that is over is seen by it.
            if let Some(Err(why)) = run.as_ref().and_then(|run| run.try_recv().ok()) {
                failed = Some(why);
            }
            match self.look(abort) {
                Look::Ready(reached) => came = Ok(reached),
                Look::Unusable(why) => came = Err(NoService::Refused(why)),
                Look::Unsettled => return false,
                Look::Absent => match failed.take() {
                    Some(why) => came = Err(NoService::Refused(why)),
                    None => {
                        // One that was run and did not fail started a service, which may yet be too busy to answer.
                        if run.is_none() {
                            run = self.only_start().map(|lock| self.run(lock));
                        }
                        return false;
                    }
                },
            }
            true
        });
        came
    }

    /// The right to start this service, which one process has at a time.
    fn only_start(&self) -> Option<SessionLock> {
        let mut hash = std::hash::DefaultHasher::new();
        self.home.state.hash(&mut hash);
        let locks = LockDir { dir: std::env::temp_dir(), owner: "ccm".into() };
        locks.acquire(&format!("ccm-opencode-{:016x}", hash.finish())).ok()
    }

    /// Runs `opencode service start` on a thread of its own, which a host that closes need not wait for. Why it failed, or was
    /// not run, comes back.
    fn run(&self, lock: SessionLock) -> mpsc::Receiver<Result<(), String>> {
        let (done, came) = mpsc::channel();
        let (service, unstarted) = (self.clone(), done.clone());
        let spawned = thread("ccm-opencode-start", move || {
            done.send(service.start_now()).ok();
            drop(lock);
        });
        if let Err(err) = spawned {
            unstarted.send(Err(format!("could not run {}: {err}", self.program.display()))).ok();
        }
        came
    }

    fn start_now(&self) -> Result<(), String> {
        // Another chat's start may have ended between this one's last look and its right to start.
        if !matches!(self.look(&Abort::default()), Look::Absent) {
            return Ok(());
        }
        let env = self.terminal()?;
        self.check_turns()?;
        let mut command = Command::new(&self.program);
        command.args(&self.args).args(["service", "start"]).env_clear().envs(&env).current_dir(std::env::temp_dir());
        let mut out = None;
        let ran = ask_once(command, &[], timing::SERVICE_START, |heard| match heard {
            Heard::Line(line) => {
                out = Some(line.to_owned()).filter(|l| !l.trim().is_empty()).or(out.take());
                None
            }
            Heard::End { status, .. } if status.is_none_or(|s| s.success()) => Some(Ok(())),
            Heard::End { stderr, .. } => {
                let last = stderr.iter().rev().find(|l| !l.trim().is_empty()).cloned().or(out.take());
                Some(Err(last.unwrap_or_else(|| "OpenCode's background service did not start".into())))
            }
        });
        ran.map_err(|why| match why {
            AskError::Unanswered(said) => said,
            why => format!("could not run {}: {why}", self.program.display()),
        })
    }

    /// Switched off, a terminal runs a private server, and a started service would be a second one on its database.
    fn is_disabled(&self) -> bool {
        let read = std::fs::read(self.home.config.join("service.json")).ok();
        read.and_then(|text| serde_json::from_slice::<Value>(&text).ok()).is_some_and(|config| config["disabled"] == true)
    }

    /// A starting service runs again every turn recorded as unfinished, also one that another program is in the middle of.
    fn check_turns(&self) -> Result<(), String> {
        let turns = unfinished(&self.home.db).unwrap_or_default();
        if turns.is_empty() {
            return Ok(());
        }
        let holders = self.holders();
        let theirs = turns.iter().find_map(|(_, busy)| match whose(Some(*busy), false, &holders) {
            Whose::Other(holder) => Some(holder),
            _ => None,
        });
        let Some(Holder { pid, name, .. }) = theirs else { return Ok(()) };
        Err(format!(
            "OpenCode is working in another program ({name}, pid {pid}), and starting its service now would run that turn twice. \
             Send again when it has finished."
        ))
    }

    /// The environment the user's terminal would start the service with. It keeps it for good, and every session of theirs
    /// gets it.
    fn terminal(&self) -> Result<BTreeMap<String, String>, String> {
        let mut env = clean(self.own.clone());
        if !env.contains_key(HOME_VAR)
            && let Some(theirs) = login_shell::terminal(&env)
        {
            // Not cleaned again: all it has beside what it was given, the user's own files export.
            env = theirs.into_iter().collect();
        }
        if let Some(name) = moved_by(&env, &self.own, &self.home) {
            return Err(format!(
                "Your terminal sets {name} in a file only interactive shells read, so ccm looks in another folder. \
                 Move it to ~/.zprofile, then run: ccm daemon reload"
            ));
        }
        let missing = self.home.env(|key| env.get(key).map(OsString::from), env.get("HOME").map(Path::new));
        env.extend(missing);
        Ok(env)
    }
}

/// `env` without what one session of an agent tells the programs in it.
fn clean(mut env: BTreeMap<String, String>) -> BTreeMap<String, String> {
    for key in scrubbed(env.keys().cloned()).iter().map(String::as_str).chain(ENV_REMOVE) {
        env.remove(key);
    }
    env
}

/// The variable that `terminal` sets and that alone moves the folders ccm runs on in `own`, which are `home`.
fn moved_by(terminal: &BTreeMap<String, String>, own: &BTreeMap<String, String>, home: &Home) -> Option<&'static str> {
    LOGIN_VARS.into_iter().find(|key| {
        let Some(value) = terminal.get(*key) else { return false };
        let mut moved = own.clone();
        moved.insert((*key).to_owned(), value.clone());
        home_in(&moved).as_ref() != Some(home)
    })
}

/// What a terminal calls `program`: the desktop app's own is on no PATH.
fn command(program: &Path) -> String {
    let path = program.to_string_lossy();
    match program.file_name() {
        Some(name) if name == BUNDLED && path.contains(|c: char| !c.is_alphanumeric() && !"/._-".contains(c)) => quote(&path),
        Some(name) if name == BUNDLED => path.into_owned(),
        _ => "opencode".to_owned(),
    }
}

/// What starts the service of `home` anew, by the program that runs it.
pub(super) fn restart(home: &Home) -> String {
    let runs = registered(home).ok().flatten().and_then(|service| arguments(service.pid).into_iter().next());
    format!("{} service restart", command(Path::new(&runs.unwrap_or_default())))
}

fn called(line: &[String]) -> Option<&str> {
    Path::new(line.first()?).file_name()?.to_str()
}

/// `opencode acp`, say, of a command line.
fn name_of(line: &[String]) -> Option<String> {
    let program = called(line)?;
    let word = line.get(1).filter(|word| !word.starts_with('-'));
    Some(word.map_or_else(|| program.to_owned(), |word| format!("{program} {word}")))
}

/// The program at `pid`, when it is OpenCode's command line. The private server that something runs is named as that.
fn holder(pid: i32) -> Option<Holder> {
    let line = arguments(pid);
    let name = name_of(&line).filter(|_| called(&line).is_some_and(is_cli))?;
    let started_ms = started_ms(pid)?;
    let parent = parent_pid(pid).filter(|_| line.iter().any(|arg| arg == "--stdio"));
    let of_parent = parent.and_then(|parent| Some((parent, name_of(&arguments(parent))?)));
    let (pid, name) = of_parent.unwrap_or((pid, name));
    Some(Holder { pid, started_ms, name })
}

impl Reach for Service {
    fn reach(&self, start: bool, abort: &Abort) -> Result<Reached, NoService> {
        let mut came = Err(NoService::NotRunning);
        timing::poll_every(timing::SERVICE_START, timing::SERVICE_STARTING, || {
            came = match self.look(abort) {
                Look::Ready(reached) => Ok(reached),
                Look::Unusable(why) => Err(NoService::Refused(why)),
                Look::Absent if start => self.start(abort),
                Look::Absent => Err(NoService::NotRunning),
                Look::Unsettled => return abort.aborted(),
            };
            true
        });
        came
    }

    fn left_behind(&self) -> bool {
        self.home.state.join("service.json").exists()
    }

    fn holders(&self) -> Vec<Holder> {
        let service = registered(&self.home).ok().flatten().map(|s| s.pid);
        holding(&self.home.db).into_iter().filter(|pid| Some(*pid) != service).filter_map(holder).collect()
    }
}
