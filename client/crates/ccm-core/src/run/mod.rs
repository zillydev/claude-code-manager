//! A supervisor is addressable by attempt even while its daemon is absent.
mod log;
mod server;
use crate::{
    process, shim,
    transport::{framing, local},
};
pub use ccm_domain::backend::run::{Attempt, RUN_PROTOCOL, Receipt, RunRequest, RunResponse};
use claude_code_manager_core::automations::plan::Active;
use serde::{Deserialize, Serialize};
pub use server::serve;
use std::{
    fs::{self, File},
    io::{self, Write},
    os::unix::{net::UnixStream, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
pub struct Launch {
    pub config: PathBuf,
    pub runtime: PathBuf,
    pub attempt: Attempt,
    pub env: Vec<(String, String)>,
    #[serde(default)]
    pub controlled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Identity {
    pub pid: i32,
    pub start: u64,
}
impl Identity {
    pub fn capture(pid: i32) -> io::Result<Self> {
        Ok(Self { pid, start: process::process_started(pid).ok_or_else(|| io::Error::other("missing process start time"))? })
    }
    pub fn alive(&self) -> bool {
        self.pid > 1 && process::process_started(self.pid) == Some(self.start)
    }
    pub fn group_alive(&self) -> bool {
        self.pid > 1 && process::process_started(self.pid).is_none_or(|stamp| stamp == self.start) && process::group_alive(self.pid)
    }
    pub fn kill(&self) {
        if self.alive() {
            // SAFETY: the PID and kernel start time identify this attempt's supervisor.
            unsafe {
                libc::kill(self.pid, libc::SIGKILL);
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Marker {
    pub supervisor: Identity,
    pub group: Identity,
}
impl Marker {
    pub fn group_alive(&self) -> bool {
        self.group.group_alive()
    }
    pub fn kill_group(&self) {
        if self.group.alive() && self.group.pid > 1 {
            // SAFETY: the watchdog holds this group ID until the group is torn down.
            unsafe {
                libc::kill(-self.group.pid, libc::SIGKILL);
            }
        }
    }
}

pub struct Files {
    pub lock: PathBuf,
    pub marker: PathBuf,
    pub exit: PathBuf,
    pub log: PathBuf,
    pub socket: PathBuf,
}
impl Files {
    pub fn new(config: &Path, runtime: &Path, id: Uuid, run: Uuid, n: u32) -> Self {
        let dir = config.join("automations").join(id.to_string());
        let base = format!("{run}-try{n}");
        let attempt = dir.join("attempts").join(&base);
        Self {
            lock: attempt.with_extension("lock"),
            marker: attempt.with_extension("start"),
            exit: attempt.with_extension("exit"),
            log: dir.join("logs").join(format!("{base}.log")),
            socket: runtime.join("runs").join(format!("{}.sock", run.simple())),
        }
    }
    pub fn held(&self) -> io::Result<bool> {
        let file = match File::open(&self.lock) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        match file.try_lock() {
            Ok(()) => Ok(false),
            Err(fs::TryLockError::WouldBlock) => Ok(true),
            Err(fs::TryLockError::Error(e)) => Err(e),
        }
    }
    pub fn read<T: serde::de::DeserializeOwned>(file: &Path) -> io::Result<Option<T>> {
        match fs::read(file) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    pub fn cleanup(&self) {
        for p in [&self.marker, &self.exit, &self.lock, &self.socket] {
            fs::remove_file(p).ok();
        }
    }
    pub fn attach(&self, attempt: &Attempt) -> io::Result<(UnixStream, RunResponse)> {
        local::verify_runtime(parent(&self.socket)?)?;
        let stream = shim::connect_socket(&self.socket)?;
        local::verify_peer(&stream)?;
        stream.set_read_timeout(Some(Duration::from_millis(500)))?;
        stream.set_write_timeout(Some(Duration::from_millis(500)))?;
        framing::write(&stream, &RunRequest::Attach { protocol: RUN_PROTOCOL, attempt: attempt.clone() })?;
        let hello = framing::read(&stream)?;
        if !matches!(&hello,RunResponse::Hello{protocol:RUN_PROTOCOL,attempt:a,..} if a==attempt) {
            return Err(io::Error::other("unexpected run Hello"));
        }
        Ok((stream, hello))
    }
    pub fn command(&self, attempt: &Attempt, cmd: RunRequest) -> io::Result<RunResponse> {
        let (stream, _) = self.attach(attempt)?;
        framing::write(&stream, &cmd)?;
        let response = framing::read(&stream)?;
        framing::write(&stream, &RunRequest::Detach).ok();
        Ok(response)
    }
}

pub fn matches_attempt(run: &Active, ctx: &Attempt) -> bool {
    run.run_id.to_string() == ctx.run_id && run.attempt == ctx.attempt
}

fn parent(path: &Path) -> io::Result<&Path> {
    path.parent().ok_or_else(|| io::Error::other("missing attempt directory"))
}

fn publish(path: &Path, data: &impl Serialize) -> io::Result<()> {
    let dir = parent(path)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut tmp, data)?;
    tmp.flush()?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path).map_err(|e| e.error)?;
    File::open(dir)?.sync_all()
}

pub fn spawn(exe: &Path, launch: &Launch) -> io::Result<()> {
    let mut command = Command::new(exe);
    command.arg("_run").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe before exec.
    unsafe {
        command.pre_exec(|| if libc::setsid() < 0 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
    let mut child = command.spawn()?;
    let stdin = child.stdin.take().ok_or_else(|| io::Error::other("missing launch pipe"))?;
    crate::util::thread("ccm-run-reap", move || {
        child.wait().ok();
    })?;
    serde_json::to_writer(stdin, launch)?;
    Ok(())
}

/// An isolated harness can stop a process at a publication boundary without racing the next write.
#[cfg(debug_assertions)]
pub fn checkpoint(runtime: &Path, stage: &str) {
    use std::io::Read;
    let path = runtime.join("test.sock");
    if !path.exists() {
        return;
    }
    if let Ok(mut stream) = shim::connect_socket(&path) {
        if local::verify_peer(&stream).is_err() {
            return;
        }
        stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
        writeln!(stream, "{stage} {}", std::process::id()).ok();
        stream.read_exact(&mut [0u8; 1]).ok();
    }
}
