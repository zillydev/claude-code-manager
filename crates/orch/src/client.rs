//! A client checks the daemon's protocol and session roots before sending a verb on its own connection.

use ccm_core::transport::local::connect_socket;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::config::OrchConfig;
use crate::protocol::{Envelope, LINE_MAX, LINE_MIN, LsSpec, Request, Response, State, line};
pub use ccm_domain::backend::wire::PROTOCOL;

pub use ccm_core::transport::framing::BRIDGE_READY;

pub fn duplex(cfg: &OrchConfig) -> io::Result<UnixStream> {
    connect_socket(&cfg.socket())
}

pub fn relay(stream: UnixStream) -> io::Result<()> {
    use std::fs::File;
    use std::os::fd::AsFd;
    // Raw descriptors avoid line buffering a binary frame until its next newline.
    let input = File::from(io::stdin().as_fd().try_clone_to_owned()?);
    let output = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    relay_between(stream, input, output)
}

/// Shuttles `input` to `stream` on a thread of its own and `stream` to `output` here, until the daemon side ends.
pub fn relay_between(
    stream: UnixStream,
    input: impl Read + Send + 'static,
    output: impl Write,
) -> io::Result<()> {
    let writer = stream.try_clone()?;
    std::thread::Builder::new()
        .name("ccm-bridge-in".into())
        .spawn(move || {
            pump(input, &writer).ok();
            writer.shutdown(std::net::Shutdown::Both).ok();
        })?;
    pump(&stream, output)
}

/// `io::copy` would splice(2) on Linux, which holds the pipe's lock while the socket is idle and blocks its reader.
fn pump(mut from: impl Read, mut to: impl Write) -> io::Result<()> {
    let mut buf = [0u8; 64 * 1024];
    loop {
        match from.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                to.write_all(&buf[..n])?;
                to.flush()?;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// What a daemon prints on stdout once its socket is up, or instead when it could not start.
pub const READY: &str = "ccm-daemon: ready";
pub const FAILED: &str = "ccm-daemon: error: ";
pub const NO_ANSWER: &str =
    "the daemon closed the connection without answering; run the command again";

/// How long a client waits for an outdated, idle daemon to exit before it starts the new one.
const RETIRE: Duration = Duration::from_secs(10);

/// How long a client that lost a start race waits for the winner's socket.
const RACE: Duration = Duration::from_secs(5);

/// The response lines of one request.
pub struct Responses {
    reader: BufReader<UnixStream>,
}

impl Responses {
    /// Fails a read that waits longer than `limit` for the next line: a caller's own bound, never a pause.
    pub fn deadline(self, limit: Duration) -> Responses {
        self.reader.get_ref().set_read_timeout(Some(limit)).ok();
        self
    }
}

impl Iterator for Responses {
    type Item = Result<Response, String>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut text = String::new();
        match self.reader.read_line(&mut text) {
            Ok(0) => None,
            Ok(_) => Some(serde_json::from_str(text.trim()).map_err(|e| {
                format!(
                    "the daemon sent a line this ccm cannot read ({e}): {}",
                    text.trim()
                )
            })),
            Err(err) => Some(Err(format!("reading the daemon's answer: {err}"))),
        }
    }
}

/// How a client starts a daemon: the command that runs one (`ccm _daemon --config …`, or a test's stand-in).
pub type Starter<'a> = &'a dyn Fn() -> Command;

/// Sends `request`, starting a daemon with `start` when none runs (`None` for a verb that never starts one), and
/// replacing an idle one of another build first.
pub fn request(
    cfg: &OrchConfig,
    request: &Request,
    start: Option<Starter<'_>>,
) -> Result<Responses, String> {
    let stream = connect(cfg, start)?;
    let Some(start) = start else {
        return send(stream, cfg, request);
    };
    let hello = send(stream, cfg, &Request::Hello)?
        .next()
        .transpose()?
        .ok_or(NO_ANSWER)?;
    match hello {
        Response::Hello {
            retiring: true,
            build,
            busy: false,
            ..
        } => {
            if !crate::lock::await_exit(cfg, RETIRE) {
                return Err(format!(
                    "the daemon of build {build} did not exit to make way for {}",
                    cfg.build_id
                ));
            }
        }
        Response::Hello {
            checks_roots: true,
            protocol: 0..=LINE_MAX,
            ..
        } => {}
        Response::Hello {
            checks_roots: true, ..
        } => return Err("incompatible daemon protocol".into()),
        Response::Hello { .. } => {
            return Err("the daemon cannot verify session roots. Wait for it to exit or set CCM_ORCH_RUNTIME_DIR to a separate directory".into());
        }
        Response::Error { message, .. } => return Err(message),
        _ => return Err("unexpected response to the daemon handshake".into()),
    }
    send(connect(cfg, Some(start))?, cfg, request)
}

pub fn listing(
    cfg: &OrchConfig,
    spec: LsSpec,
    timeout: Option<Duration>,
) -> Result<Response, String> {
    let mut replies = request(cfg, &Request::Ls(spec), None)?;
    if let Some(timeout) = timeout {
        replies = replies.deadline(timeout);
    }
    let mut response = replies.next().transpose()?.ok_or(NO_ANSWER)?;
    if let Response::Listing(list) = &mut response {
        // Older daemons ignore the flags. Only their live index distinguishes a failed turn from a dead host.
        if spec.live && !list.live_only {
            let index = crate::journal::Journal::new(&cfg.state_dir).read_index();
            list.sessions.retain(|row| match row.state {
                State::Failed => index
                    .sessions
                    .iter()
                    .any(|host| host.session == row.session),
                state => state.warm(),
            });
            list.live_only = true;
        }
        list.omitted += spec.truncate(&mut list.sessions);
    }
    Ok(response)
}

fn send(mut stream: UnixStream, cfg: &OrchConfig, request: &Request) -> Result<Responses, String> {
    let envelope = Envelope {
        build: cfg.build_id.clone(),
        protocol_min: LINE_MIN,
        protocol_max: LINE_MAX,
        roots: Some(Box::new(cfg.session_roots())),
        request: request.clone(),
    };
    writeln!(stream, "{}", line(&envelope)).map_err(|e| format!("writing to the daemon: {e}"))?;
    Ok(Responses {
        reader: BufReader::new(stream),
    })
}

/// Whether a daemon listens now; an error when this process may not even ask (a sandbox).
pub fn running(cfg: &OrchConfig) -> Result<bool, String> {
    match connect_socket(&cfg.socket()) {
        Ok(_) => Ok(true),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(false)
        }
        Err(err) => Err(sandboxed(cfg, &err)),
    }
}

/// A connection to the daemon, started with `start` when none listens.
fn connect(cfg: &OrchConfig, start: Option<Starter<'_>>) -> Result<UnixStream, String> {
    cfg.check_socket()?;
    let socket = cfg.socket();
    match connect_socket(&socket) {
        Ok(stream) => return Ok(stream),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) => {}
        Err(err) => return Err(sandboxed(cfg, &err)),
    }
    let Some(start) = start else {
        return Err(format!(
            "no ccm session daemon runs (nothing listens on {}); spawn or send to start one",
            socket.display()
        ));
    };
    spawn_daemon(cfg, start())?;
    let mut last = None;
    let up = ccm_core::timing::poll_until(RACE, || match connect_socket(&socket) {
        Ok(stream) => {
            last = Some(stream);
            true
        }
        Err(_) => false,
    });
    last.filter(|_| up).ok_or_else(|| {
        format!(
            "the daemon started but nothing listens on {}",
            socket.display()
        )
    })
}

fn sandboxed(cfg: &OrchConfig, err: &io::Error) -> String {
    format!(
        "this process may not reach the ccm session daemon's socket {} ({err}): an OS sandbox is likely denying it. Run \
         `ccm session` outside the sandbox, or allow that path; no daemon was started.",
        cfg.socket().display()
    )
}

/// Starts a detached daemon with a clean session environment and waits for readiness or a competing daemon.
pub fn spawn_daemon(cfg: &OrchConfig, mut command: Command) -> Result<(), String> {
    cfg.prepare_runtime()?;
    if cfg!(target_os = "linux") && crate::service::start_installed(cfg)? {
        // A failed unit start must never create a second daemon outside the managed slice.
        return Ok(());
    }
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&cfg.state_dir)
        .map_err(|e| format!("could not make {}: {e}", cfg.state_dir.display()))?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(cfg.state_dir.join("daemon.log"))
        .map_err(|e| format!("the daemon's log: {e}"))?;
    let inherited = std::env::vars_os().filter_map(|(k, _)| k.into_string().ok());
    let set = command
        .get_envs()
        .filter_map(|(k, _)| k.to_str().map(str::to_owned));
    for key in ccm_core::real::scrubbed(inherited.chain(set)) {
        command.env_remove(key);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(log));
    // SAFETY: only the async-signal-safe setsid syscall runs in the child before exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("could not start the daemon: {e}"))?;
    let out = child
        .stdout
        .take()
        .ok_or("the daemon's stdout was not set up")?;
    for text in BufReader::new(out).lines() {
        let text = text.map_err(|e| format!("reading the daemon's start: {e}"))?;
        if text == READY {
            return Ok(());
        }
        if let Some(why) = text.strip_prefix(FAILED) {
            // Another client's daemon took the runtime dir first: it serves this client too.
            return if why.starts_with(crate::lock::RUNTIME_HELD) {
                Ok(())
            } else {
                Err(format!("the daemon could not start: {why}"))
            };
        }
    }
    Err(format!(
        "the daemon exited before it was ready; see {}",
        cfg.state_dir.join("daemon.log").display()
    ))
}

#[cfg(test)]
mod tests {
    use super::relay_between;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc;
    use std::time::Duration;

    /// Long enough for a busy machine, short enough that a stalled pipe fails the test instead of hanging it.
    const ROUND_TRIP: Duration = Duration::from_secs(5);

    #[test]
    fn a_bridge_relays_interactive_round_trips_over_pipes_while_the_socket_stays_open() {
        let (input, mut to_bridge) = std::io::pipe().unwrap();
        let (from_bridge, output) = std::io::pipe().unwrap();
        let (bridge_end, daemon) = UnixStream::pair().unwrap();
        // The daemon answers each line and keeps its socket open between requests, as an attached one does.
        let daemon_thread = std::thread::spawn(move || {
            let mut writer = daemon.try_clone().unwrap();
            for line in BufReader::new(daemon).lines() {
                let Ok(line) = line else { break };
                writeln!(writer, "re {line}").unwrap();
            }
        });
        let (done_tx, done) = mpsc::channel();
        std::thread::spawn(move || done_tx.send(relay_between(bridge_end, input, output).is_ok()));
        let (reply_tx, replies) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(from_bridge).lines() {
                let Ok(line) = line else { break };
                if reply_tx.send(line).is_err() {
                    break;
                }
            }
        });
        for n in 0..50 {
            writeln!(to_bridge, "ping {n}").unwrap();
            let reply = replies.recv_timeout(ROUND_TRIP);
            assert_eq!(
                reply.ok(),
                Some(format!("re ping {n}")),
                "round trip {n} stalled"
            );
        }
        drop(to_bridge);
        daemon_thread.join().unwrap();
        assert_eq!(
            done.recv_timeout(ROUND_TRIP).ok(),
            Some(true),
            "the bridge ends with its input"
        );
    }
}
