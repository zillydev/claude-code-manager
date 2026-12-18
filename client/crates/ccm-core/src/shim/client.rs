use std::io::{self, BufRead, BufReader};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use super::{FAILED, READY, ShimLaunch};
use crate::timing;
use crate::transport::{framing, local};
use crate::util::{lock, thread, wait};
use ccm_domain::backend::chat::{ChatCommand, HostExit};
use ccm_domain::backend::shim::{SHIM_PROTOCOL, ShimHello, ShimRequest, ShimResponse};

pub(crate) struct Connection {
    pub hello: Box<ShimHello>,
    path: PathBuf,
    stream: UnixStream,
}

impl Connection {
    pub fn spawn(exe: &Path, launch: ShimLaunch) -> io::Result<Self> {
        let mut cmd = Command::new(exe);
        cmd.arg("_shim").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        // SAFETY: only the async-signal-safe setsid runs between fork and exec.
        unsafe {
            cmd.pre_exec(|| if libc::setsid() == -1 { Err(io::Error::last_os_error()) } else { Ok(()) });
        }
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().ok_or_else(|| io::Error::other("missing shim stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| io::Error::other("missing shim stdout"))?;
        thread("ccm-shim-reap", move || {
            child.wait().ok();
        })?;
        serde_json::to_writer(stdin, &launch)?;
        for line in BufReader::new(stdout).lines() {
            let line = line?;
            if line == READY {
                return Self::connect(&launch.socket());
            }
            if let Some(why) = line.strip_prefix(FAILED) {
                return Err(io::Error::other(why.to_owned()));
            }
        }
        Err(io::Error::other("shim exited before ready"))
    }

    fn open(path: &Path) -> io::Result<UnixStream> {
        local::verify_runtime(path.parent().ok_or_else(|| io::Error::other("missing shim directory"))?)?;
        let stream = super::socket_path(path, |path| UnixStream::connect(path))?;
        local::verify_peer(&stream)?;
        Ok(stream)
    }

    pub fn stale(path: &Path, err: &io::Error) -> bool {
        use io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionRefused, ConnectionReset, InvalidInput, NotConnected, UnexpectedEof};
        if err.kind() == ConnectionRefused {
            return true;
        }
        // A concurrent fork can hold the listener until exec even after the peer dies during the handshake.
        matches!(err.kind(), BrokenPipe | ConnectionReset | ConnectionAborted | UnexpectedEof | NotConnected | InvalidInput)
            && timing::poll_until(timing::PIPE_DRAIN, || Self::open(path).is_err_and(|e| e.kind() == ConnectionRefused))
    }

    pub fn connect(path: &Path) -> io::Result<Self> {
        let stream = Self::open(path)?;
        stream.set_write_timeout(Some(timing::HOST_END))?;
        stream.set_read_timeout(Some(timing::HOST_END))?;
        framing::write(&stream, &ShimRequest::Attach { protocol_min: SHIM_PROTOCOL, protocol_max: SHIM_PROTOCOL })?;
        let hello = match framing::read(&stream)? {
            ShimResponse::Hello(hello)
                if hello.protocol == SHIM_PROTOCOL && path.file_stem() == Some(hello.launch_id.as_str().as_ref()) =>
            {
                hello
            }
            ShimResponse::Error { message } => return Err(io::Error::other(message)),
            _ => return Err(io::Error::other("invalid shim Hello")),
        };
        stream.set_read_timeout(None)?;
        stream.set_write_timeout(None)?;
        Ok(Self { stream, hello, path: path.to_owned() })
    }

    pub fn listen(self, receive: impl Fn(ShimResponse) + Send + 'static) -> io::Result<(Box<ShimHello>, Arc<Client>)> {
        let (tx, rx) = mpsc::channel();
        let stream = Arc::new(self.stream);
        let progress = Arc::new(Progress::default());
        lock(&progress.state).link = Some(stream.clone());
        let writer = progress.clone();
        thread("ccm-shim-write", move || writer.write(rx))?;
        let client = Client { tx, progress: progress.clone(), pgid: self.hello.pgid };
        let identity = (self.hello.pid, self.hello.started_ms);
        thread("ccm-shim-read", move || {
            progress.read(stream, &self.path, identity, receive);
            progress.finish();
        })?;
        Ok((self.hello, Arc::new(client)))
    }
}

pub(crate) struct Client {
    tx: mpsc::Sender<ShimRequest>,
    progress: Arc<Progress>,
    pub pgid: Option<i32>,
}

#[derive(Default)]
struct Progress {
    state: Mutex<Barrier>,
    changed: Condvar,
}

#[derive(Default)]
struct Barrier {
    link: Option<Arc<UnixStream>>,
    commands: u64,
    sent: u64,
    completed: u64,
    issued: u64,
    sync_sent: u64,
    synced: u64,
    detaching: bool,
    ended: bool,
}

impl Progress {
    fn finish(&self) {
        let mut state = lock(&self.state);
        state.ended = true;
        if let Some(link) = state.link.take() {
            link.shutdown(Shutdown::Both).ok();
        }
        self.changed.notify_all();
    }

    fn write(&self, requests: mpsc::Receiver<ShimRequest>) {
        for request in requests {
            let link = {
                let mut state = lock(&self.state);
                while !state.ended && state.link.is_none() {
                    state = self.changed.wait(state).unwrap_or_else(std::sync::PoisonError::into_inner);
                }
                let Some(link) = state.link.clone() else { return };
                match request {
                    ShimRequest::Command { .. } => state.sent += 1,
                    ShimRequest::SyncDisk { seq } => state.sync_sent = seq,
                    _ => {}
                }
                link
            };
            if framing::write(&*link, &request).is_err() {
                link.shutdown(Shutdown::Both).ok();
                let mut state = lock(&self.state);
                state.link.take_if(|current| Arc::ptr_eq(current, &link));
            }
            if matches!(request, ShimRequest::Detach) {
                return;
            }
        }
    }

    fn read(&self, mut stream: Arc<UnixStream>, path: &Path, identity: (u32, i64), receive: impl Fn(ShimResponse)) {
        loop {
            match framing::read(&*stream) {
                Ok(frame @ ShimResponse::CommandDone { .. }) => {
                    receive(frame);
                    lock(&self.state).completed += 1;
                    self.changed.notify_all();
                }
                Ok(ShimResponse::Detached) => return,
                Ok(ShimResponse::DiskSynced { seq }) => {
                    lock(&self.state).synced = seq;
                    self.changed.notify_all();
                }
                Ok(frame @ ShimResponse::Exited { .. }) => {
                    receive(frame);
                    return;
                }
                Ok(frame) => receive(frame),
                Err(err) => {
                    lock(&self.state).link = None;
                    stream.shutdown(Shutdown::Both).ok();
                    match self.reconnect(path, identity, &receive) {
                        Ok(Some(link)) => stream = link,
                        Ok(None) => return,
                        Err(reason) => {
                            receive(ShimResponse::Exited {
                                exit: HostExit {
                                    code: None,
                                    stderr_tail: vec![format!("shim exited: {reason} ({err})")],
                                    closed: false,
                                    at_start: false,
                                    during_turn: false,
                                    spawn_failed: false,
                                },
                            });
                            return;
                        }
                    }
                }
            }
        }
    }

    fn reconnect(&self, path: &Path, identity: (u32, i64), receive: &impl Fn(ShimResponse)) -> io::Result<Option<Arc<UnixStream>>> {
        let mut delay = timing::POLL_INTERVAL;
        loop {
            let (uncertain, sync) = {
                let state = lock(&self.state);
                if state.detaching || state.ended {
                    return Ok(None);
                }
                (state.completed != state.sent, (state.synced < state.sync_sent).then_some(state.sync_sent))
            };
            match Connection::connect(path) {
                Ok(connection) => {
                    if (connection.hello.pid, connection.hello.started_ms) != identity {
                        return Err(io::Error::other("the socket belongs to a different shim generation"));
                    }
                    let link = Arc::new(connection.stream);
                    receive(ShimResponse::Hello(connection.hello));
                    // Disk barriers can run again. A command may already have reached the CLI.
                    if uncertain {
                        receive(ShimResponse::Error {
                            message: "Command delivery is uncertain. Check the session before retrying.".into(),
                        });
                    }
                    if let Some(seq) = sync
                        && framing::write(&*link, &ShimRequest::SyncDisk { seq }).is_err()
                    {
                        continue;
                    }
                    let mut state = lock(&self.state);
                    if state.detaching || state.ended {
                        return Ok(None);
                    }
                    state.completed = state.sent;
                    state.link = Some(link.clone());
                    self.changed.notify_all();
                    return Ok(Some(link));
                }
                Err(e)
                    if Connection::stale(path, &e)
                        || e.kind() == io::ErrorKind::NotFound && !crate::process::process_alive(identity.0 as i32) =>
                {
                    return Err(e);
                }
                Err(_) => {
                    let state = lock(&self.state);
                    if !state.ended && !state.detaching {
                        drop(wait(&self.changed, state, delay));
                    }
                    delay = (delay * 2).min(timing::PIPE_DRAIN);
                }
            }
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.progress.finish();
    }
}

impl Client {
    pub fn command(&self, command: ChatCommand, owner: Option<u64>) {
        let mut state = lock(&self.progress.state);
        state.commands += 1;
        self.tx.send(ShimRequest::Command { command, owner }).ok();
    }

    pub fn sync(&self) {
        let seq = {
            let mut state = lock(&self.progress.state);
            state.issued += 1;
            let seq = state.issued;
            if self.tx.send(ShimRequest::SyncDisk { seq }).is_err() {
                return;
            }
            seq
        };
        self.wait("disk sync", timing::HOST_END, |state| state.synced >= seq);
    }

    pub fn detach(&self) {
        lock(&self.progress.state).detaching = true;
        self.progress.changed.notify_all();
        self.tx.send(ShimRequest::Detach).ok();
    }

    pub fn flush(&self) {
        let issued = lock(&self.progress.state).commands;
        self.wait("command", timing::HOST_END, |state| state.completed >= issued);
    }

    pub fn wait_end(&self) {
        self.wait("shutdown", timing::HOST_END, |_| false);
    }

    fn wait(&self, operation: &str, timeout: Duration, done: impl Fn(&Barrier) -> bool) {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.progress.state);
        while !state.ended && !done(&state) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                eprintln!("ccm-core: timed out waiting for shim {operation} acknowledgement");
                break;
            }
            state = wait(&self.progress.changed, state, left);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_acknowledgements_leave_the_stream_open() -> io::Result<()> {
        let (local, peer) = UnixStream::pair()?;
        let link = Arc::new(local);
        let progress = Arc::new(Progress::default());
        lock(&progress.state).link = Some(link.clone());
        let (tx, _rx) = mpsc::channel();
        let client = Client { tx, progress, pgid: None };
        client.wait("disk sync", Duration::ZERO, |state| state.synced >= 1);
        client.wait("command", Duration::ZERO, |state| state.completed >= 1);
        let late = ShimResponse::DiskSynced { seq: 1 };
        framing::write(&peer, &late)?;
        assert_eq!(framing::read::<ShimResponse>(&*link)?, late, "a deadline cannot invalidate the live shim connection");
        Ok(())
    }
}
