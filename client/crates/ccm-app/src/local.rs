//! The helper resolves the runtime directory and races to start a daemon on each attachment.
use ccm_core::{
    MultiBackend,
    real::is_runnable,
    transport::{Connection, DaemonBackend, LocalSocketTransport, SshBridgeTransport, Transport},
};
use std::{
    io,
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

pub fn helper(exe: &Path, development: bool) -> Result<Command, String> {
    let sibling = exe.with_file_name("ccm");
    if is_runnable(&sibling) {
        return Ok(Command::new(sibling));
    }
    if development {
        return Ok(Command::new("ccm"));
    }
    Err(format!("missing executable helper {}", sibling.display()))
}

#[derive(Clone)]
struct Desktop(Arc<Mutex<Command>>);

impl Transport for Desktop {
    fn open(&self) -> io::Result<Connection> {
        let mut child = self.0.lock().unwrap_or_else(PoisonError::into_inner).spawn()?;
        if !ccm_core::timing::poll_until(Duration::from_secs(15), || !matches!(child.try_wait(), Ok(None))) {
            child.kill().ok();
            child.wait().ok();
            return Err(io::Error::new(io::ErrorKind::TimedOut, "ccm _attach timed out"));
        }
        let output = child.wait_with_output()?;
        if !output.status.success() {
            return Err(io::Error::other(format!("ccm _attach failed: {}", String::from_utf8_lossy(&output.stderr).trim())));
        }
        let path = String::from_utf8(output.stdout).map_err(io::Error::other)?;
        let socket = Path::new(path.trim_end_matches('\n'));
        if !socket.is_absolute() {
            return Err(io::Error::other("ccm returned no absolute socket path"));
        }
        LocalSocketTransport(socket.into()).open()
    }
}

pub fn attach(mut command: Command, cache: std::path::PathBuf, ssh: SshBridgeTransport) -> Result<MultiBackend, String> {
    command.arg("_attach").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let backend = DaemonBackend::connect(
        &Desktop(Arc::new(Mutex::new(command))),
        env!("CARGO_PKG_VERSION").into(),
        ccm_domain::backend::wire::Attach { local_preferences: true, ..Default::default() },
    )?;
    backend.ping()?;
    MultiBackend::new(backend, cache, Arc::new(ssh))
}
