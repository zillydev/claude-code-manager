use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use super::{FAILED, READY, ShimLaunch};
use crate::hosts::Hosts;
use crate::transport::{framing, local};
use crate::{timing, util};
use ccm_domain::backend::chat::{ChatEvent, HostExit, HostPhase};
use ccm_domain::backend::shim::{SHIM_PROTOCOL, ShimHello, ShimRequest, ShimResponse};
use ccm_domain::usage::UsageUpdate;
use ccm_domain::{Event, SessionId};

enum Output {
    Batch(Vec<Event>, i64),
    Attach(UnixStream, Box<ShimHello>),
    /// A daemon that came once the host had ended.
    Late(UnixStream),
    Done(ccm_domain::backend::chat::Applied),
    Synced(u64),
    Detach,
}

struct Socket(PathBuf);
impl Drop for Socket {
    fn drop(&mut self) {
        fs::remove_file(&self.0).ok();
    }
}

/// Runs only in the dedicated _shim process. The launch pipe can carry provider credentials.
pub fn serve(input: impl Read) -> io::Result<()> {
    let result = serde_json::from_reader(input).map_err(io::Error::from).and_then(run);
    if let Err(err) = &result {
        writeln!(io::stdout(), "{FAILED}{err}").ok();
    }
    result
}

fn run(launch: ShimLaunch) -> io::Result<()> {
    // SAFETY: the launcher may already have made this process a session leader before exec.
    if unsafe { libc::getsid(0) != libc::getpid() && libc::setsid() == -1 } {
        return Err(io::Error::last_os_error());
    }
    let null = OpenOptions::new().read(true).write(true).open("/dev/null")?;
    let id = launch.spec.session.clone();
    let ttl = Duration::from_millis(launch.idle_ttl_ms);
    let started = util::now_ms();
    local::prepare_runtime(&launch.dir)?;
    let held = launch.locks.acquire(id.as_str()).map_err(io::Error::other)?;
    let path = launch.socket();
    // A rekeyed shim can still listen under its launch ID while holding the canonical ID's lock.
    if path.symlink_metadata().is_ok_and(|meta| meta.file_type().is_socket())
        && super::connect_socket(&path).is_err_and(|e| e.kind() == io::ErrorKind::ConnectionRefused)
    {
        fs::remove_file(&path)?;
    }
    let listener = super::bind_socket(&path)?;
    let socket = Socket(path);
    fs::set_permissions(&socket.0, fs::Permissions::from_mode(0o600))?;
    let (tx, rx) = mpsc::channel();
    let events = tx.clone();
    let hosts = Hosts::single(
        launch,
        held,
        Arc::new(move |batch| {
            events.send(Output::Batch(batch, util::now_ms())).ok();
        }),
    )
    .map_err(io::Error::other)?;
    let reader = hosts.clone();
    let session = id.clone();
    util::thread("ccm-shim-accept", move || {
        for stream in listener.incoming().flatten() {
            connection(&reader, &session, started, stream, &tx).ok();
        }
    })?;
    writeln!(io::stdout(), "{READY}")?;
    io::stdout().flush()?;
    for fd in 0..=2 {
        // SAFETY: these process-wide descriptors refer only to the launcher's pipes.
        if unsafe { libc::dup2(null.as_raw_fd(), fd) } == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    pump(&hosts, &id, ttl, started, rx, socket);
    Ok(())
}

fn connection(hosts: &Hosts, id: &SessionId, started: i64, stream: UnixStream, tx: &mpsc::Sender<Output>) -> io::Result<()> {
    local::verify_peer(&stream)?;
    stream.set_read_timeout(Some(timing::HOST_END))?;
    stream.set_write_timeout(Some(timing::HOST_END))?;
    let compatible = matches!(framing::read(&stream)?, ShimRequest::Attach { protocol_min, protocol_max }
        if (protocol_min..=protocol_max).contains(&SHIM_PROTOCOL));
    if !compatible {
        return framing::write(&stream, &ShimResponse::Error { message: "expected compatible shim Attach".into() });
    }
    stream.set_read_timeout(None)?;
    let writer = stream.try_clone()?;
    let mut hosted = false;
    hosts.shim_hello(id, started, |hello| {
        hosted = true;
        tx.send(Output::Attach(writer, Box::new(hello))).ok();
    });
    if !hosted {
        tx.send(Output::Late(stream)).ok();
        return Ok(());
    }
    while let Ok(request) = framing::read(&stream) {
        match request {
            ShimRequest::Command { command, owner } => {
                let wants = hosts.shim_command(id, command, owner);
                tx.send(Output::Done(wants)).ok();
            }
            ShimRequest::SyncDisk { seq } => {
                hosts.before_disk_delta(id);
                tx.send(Output::Synced(seq)).ok();
            }
            ShimRequest::Detach | ShimRequest::Attach { .. } => break,
        }
    }
    tx.send(Output::Detach).ok();
    Ok(())
}

fn pump(hosts: &Hosts, id: &SessionId, ttl: Duration, started: i64, rx: mpsc::Receiver<Output>, socket: Socket) {
    let mut link = Link::default();
    let mut last_wire = started;
    let mut deadline = Instant::now().checked_add(ttl);
    // A shim is launched for a prompt, which follows the attach. Until then an end waits here, for the prompt to go back.
    let (mut commanded, mut ended) = (false, None);
    loop {
        let next = match deadline {
            None => rx.recv().ok(),
            Some(end) => match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(output) => Some(output),
                Err(mpsc::RecvTimeoutError::Disconnected) => None,
                Err(mpsc::RecvTimeoutError::Timeout) if ended.is_some() => None,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    deadline = None;
                    hosts.reap_idle(id);
                    continue;
                }
            },
        };
        match next {
            Some(Output::Batch(batch, at)) => {
                let mut exit = None;
                for event in batch {
                    match event {
                        Event::Activity(rows) => {
                            if let Some(row) = rows.first() {
                                if row.state.is_busy() || row.phase == HostPhase::Closing {
                                    deadline = None;
                                } else if deadline.is_none() {
                                    deadline = Instant::now().checked_add(ttl);
                                }
                                link.write(&ShimResponse::State { state: row.state });
                            }
                        }
                        Event::Chat(env) => match env.event {
                            ChatEvent::Exit { exit: report } => exit = Some(report),
                            event => {
                                if !matches!(
                                    event,
                                    ChatEvent::Snapshot { .. } | ChatEvent::Returned { .. } | ChatEvent::CloseRefused { .. }
                                ) {
                                    last_wire = at;
                                }
                                link.event(event);
                            }
                        },
                        Event::Usage { update: UsageUpdate::Heard { usage }, .. } => link.event(ChatEvent::Usage { usage }),
                        Event::Failed { what, error } => {
                            link.write(&ShimResponse::Error { message: format!("{what}: {error}") });
                        }
                        _ => {}
                    }
                }
                if let Some(exit) = exit {
                    if !link.attached {
                        return refuse(&rx, start_failure(&link.buffered, exit));
                    }
                    if commanded {
                        return exited(link, socket, exit);
                    }
                    ended = Some(exit);
                    deadline = Instant::now().checked_add(timing::HOST_END);
                }
            }
            Some(Output::Attach(stream, mut hello)) => {
                hello.last_wire_ms = last_wire;
                link.attach(stream, hello);
            }
            // Its host's end is behind it in the queue, and nothing else keeps a daemon from a hello.
            Some(Output::Late(_)) => {}
            Some(Output::Done(wants)) => {
                link.write(&ShimResponse::CommandDone { wants });
                commanded = true;
                if let Some(exit) = ended.take() {
                    return exited(link, socket, exit);
                }
            }
            Some(Output::Synced(seq)) => {
                link.write(&ShimResponse::DiskSynced { seq });
            }
            Some(Output::Detach) => {
                link.write(&ShimResponse::Detached);
                link.stream = None;
            }
            None => {
                if let Some(exit) = ended {
                    exited(link, socket, exit);
                }
                return;
            }
        }
    }
}

fn exited(mut link: Link, socket: Socket, exit: HostExit) {
    drop(socket);
    link.write(&ShimResponse::Exited { exit });
}

/// Answers the daemon that launched this shim with `why` its start failed. It attaches only once the shim is up, and a
/// start can be over before that.
fn refuse(rx: &mpsc::Receiver<Output>, why: String) {
    let end = Instant::now() + timing::HOST_END;
    while let Ok(output) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        if let Output::Late(stream) = output {
            framing::write(&stream, &ShimResponse::Error { message: why }).ok();
            return;
        }
    }
}

fn start_failure(said: &[ChatEvent], exit: HostExit) -> String {
    let failure = said.iter().rev().find_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure.message.clone()) } else { None });
    let printed = (!exit.stderr_tail.is_empty()).then(|| exit.stderr_tail.join("\n"));
    let status = exit.code.map(|code| format!("exit status {code}"));
    failure.or(printed).or(status).unwrap_or_else(|| "the CLI exited at once".into())
}

const LIMIT: usize = 4096;

#[derive(Default)]
struct Link {
    stream: Option<UnixStream>,
    /// A daemon was told of the host, now or before.
    attached: bool,
    buffered: Vec<ChatEvent>,
    overflowed: bool,
}

impl Link {
    fn write(&mut self, response: &ShimResponse) -> bool {
        let Some(stream) = &self.stream else { return false };
        if framing::write(stream, response).is_ok() {
            return true;
        }
        stream.shutdown(Shutdown::Both).ok();
        self.stream = None;
        false
    }

    fn event(&mut self, event: ChatEvent) {
        let response = ShimResponse::Event { event };
        if self.write(&response) || self.overflowed {
            return;
        }
        if self.buffered.len() == LIMIT {
            self.buffered.clear();
            self.overflowed = true;
        } else if let ShimResponse::Event { event } = response {
            self.buffered.push(event);
        }
    }

    fn attach(&mut self, stream: UnixStream, mut hello: Box<ShimHello>) {
        hello.buffered = std::mem::take(&mut self.buffered);
        hello.overflowed = self.overflowed;
        let mut response = ShimResponse::Hello(hello);
        let mut result = framing::write(&stream, &response);
        if result.as_ref().is_err_and(framing::too_large)
            && let ShimResponse::Hello(hello) = &mut response
        {
            hello.buffered.clear();
            hello.overflowed = true;
            result = framing::write(&stream, &response);
        }
        if result.is_ok() {
            self.attached = true;
            self.stream = Some(stream);
            self.overflowed = false;
        } else if let ShimResponse::Hello(hello) = response {
            stream.shutdown(Shutdown::Both).ok();
            self.buffered = hello.buffered;
            self.overflowed = hello.overflowed;
        }
    }
}

#[cfg(test)]
mod tests {
    use ccm_domain::backend::chat::TurnFailure;

    use super::*;

    #[test]
    fn a_failed_start_is_told_by_the_most_that_was_said_of_it() {
        let failure = TurnFailure {
            kind: "session_start".into(),
            status: None,
            message: "the session is gone".into(),
            resets_at: None,
            action_url: None,
            prompts: Vec::new(),
            texts: Vec::new(),
            stop_reason: None,
            limit: None,
        };
        let told = |said: &[ChatEvent], printed: &[&str], code| {
            let stderr_tail = printed.iter().map(|l| (*l).to_owned()).collect();
            start_failure(said, HostExit { code, stderr_tail, closed: false, at_start: true, during_turn: false, spawn_failed: false })
        };
        assert_eq!(told(&[ChatEvent::Failure { failure }], &["boom"], Some(1)), "the session is gone");
        assert_eq!(told(&[], &["boom", "at line 3"], Some(1)), "boom\nat line 3");
        assert_eq!(told(&[], &[], Some(1)), "exit status 1");
        assert_eq!(told(&[], &[], None), "the CLI exited at once");
    }

    #[test]
    fn overflow_discards_the_entire_partial_replay() {
        let mut link = Link::default();
        for _ in 0..LIMIT {
            link.event(ChatEvent::Detached { active: true });
        }
        assert_eq!(link.buffered.len(), LIMIT);
        for _ in 0..2 {
            link.event(ChatEvent::Detached { active: false });
            assert!(link.overflowed && link.buffered.is_empty(), "only a full snapshot is valid after a gap");
        }
    }
}
