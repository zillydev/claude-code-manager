//! A client checks the daemon's protocol and session roots before sending a verb on its own connection.

use ccm_core::transport::local::connect_socket;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::config::OrchConfig;
use crate::protocol::{Envelope, LINE_MAX, LsSpec, OPENCODE_LINE, Request, Response, State, line};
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

/// Deadline for a handoff, shared by the caller and reconnecting peers.
pub(crate) const RETIRE: Duration = Duration::from_secs(30);

/// How long a client that lost a start race waits for the winner's socket.
const RACE: Duration = Duration::from_secs(5);

mod responses;
pub use responses::{Lease, Responses};

/// How a client starts a daemon: the command that runs one (`ccm _daemon --config …`, or a test's stand-in).
pub type Starter<'a> = &'a dyn Fn() -> Command;

/// Sends `request`, starting a daemon with `start` when none runs (`None` for a verb that never starts one), and
/// upgrading a compatible daemon only for a newer executable.
pub fn request(
    cfg: &OrchConfig,
    request: &Request,
    start: Option<Starter<'_>>,
) -> Result<Responses, String> {
    if start.is_some() {
        await_replacement(cfg)?;
    }
    // Not every verb without a starter: the replacing client itself lists sessions while it holds the lock.
    let stream = if start.is_some() || matches!(request, Request::Watch { .. }) {
        connect_settled(cfg, start)?
    } else {
        connect(cfg, None)?
    };
    let Some(start) = start.filter(|_| !matches!(request, Request::Reload)) else {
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
            protocol: PROTOCOL,
            build,
            ..
        } if auto_reload_build(cfg)
            .as_deref()
            .is_some_and(|target| crate::config::is_newer_build(target, &build)) =>
        {
            replace(cfg, start, Some(build), auto_reload_build(cfg))?;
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
    if request.minimum() >= OPENCODE_LINE {
        speaks(cfg, start, request.minimum())?;
    }
    send(connect_settled(cfg, Some(start))?, cfg, request)
}

/// Asks the daemon that will take a request for the line it speaks: one too old can't read the request at all, so its own
/// refusal would blame this ccm. It may still run after an automatic replacement, which leaves live sessions alone.
fn speaks(cfg: &OrchConfig, start: Starter<'_>, minimum: u32) -> Result<(), String> {
    let hello = send(connect_settled(cfg, Some(start))?, cfg, &Request::Hello)?
        .next()
        .transpose()?
        .ok_or(NO_ANSWER)?;
    match hello {
        Response::Hello { line, .. } if line >= minimum => Ok(()),
        Response::Hello { build, .. } => Err(format!(
            "the running ccm daemon (build {build}) is older than this ccm and does not know OpenCode. Replace it with: \
             ccm daemon reload"
        )),
        Response::Error { message, .. } => Err(message),
        _ => Err("unexpected response to the daemon handshake".into()),
    }
}

/// Keep the stream open through the archive. An unknown verb or a silent peer grants nothing.
pub fn reserve_workspace(
    cfg: &OrchConfig,
    workspace: String,
    exclude: Option<String>,
) -> Result<Lease, String> {
    let request = Request::ReserveWorkspace { workspace, exclude };
    let mut lease = self::request(cfg, &request, None)?.deadline(RACE);
    match lease.next().transpose()?.ok_or(NO_ANSWER)? {
        Response::Reserved => Ok(Lease(lease)),
        Response::Error { message, .. } => Err(message),
        _ => Err("the daemon did not reserve the workspace".into()),
    }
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

fn send(stream: UnixStream, cfg: &OrchConfig, request: &Request) -> Result<Responses, String> {
    send_checked(stream, cfg, request, None, None)
}

fn send_checked(
    stream: UnixStream,
    cfg: &OrchConfig,
    request: &Request,
    expected_build: Option<String>,
    build_override: Option<String>,
) -> Result<Responses, String> {
    let envelope = Envelope {
        build: build_override.unwrap_or_else(|| cfg.build_id.clone()),
        protocol_min: request.minimum(),
        protocol_max: LINE_MAX,
        roots: Some(Box::new(cfg.session_roots())),
        watch_id: matches!(request, Request::Watch { .. })
            .then(|| ccm_core::hosts::new_prompt_id().0),
        expected_build,
        request: request.clone(),
    };
    Responses::send(stream, cfg, envelope)
}

/// Build stamp of the binary that `spawn_daemon` will launch: the installed service's configured
/// executable when a user service applies, otherwise this caller's `build_id`.
fn auto_reload_build(cfg: &OrchConfig) -> Option<String> {
    match crate::service::configured_executable(cfg) {
        Some(exe) => crate::config::build_id_for(&exe),
        None => Some(cfg.build_id.clone()),
    }
}

fn write_request(mut stream: &UnixStream, envelope: &Envelope) -> Result<(), String> {
    writeln!(stream, "{}", line(envelope)).map_err(|e| format!("writing to the daemon: {e}"))
}

/// Explicit reload never creates a daemon where none was listening.
pub fn reload(cfg: &OrchConfig, start: Starter<'_>) -> Result<bool, String> {
    if !running(cfg)? {
        return Ok(false);
    }
    replace(cfg, start, None, None)?;
    Ok(true)
}

fn await_replacement(cfg: &OrchConfig) -> Result<(), String> {
    if !ccm_core::timing::poll_until(RETIRE, || !crate::lock::replacing_now(cfg)) {
        return Err("another ccm is still replacing the daemon".into());
    }
    Ok(())
}

fn replace(
    cfg: &OrchConfig,
    start: Starter<'_>,
    expected: Option<String>,
    reload_build: Option<String>,
) -> Result<(), String> {
    let automatic = expected.is_some();
    let _transition = match crate::lock::replacing(cfg) {
        Ok(guard) => guard,
        Err(_) if automatic => return await_replacement(cfg),
        Err(err) => return Err(err),
    };
    // A daemon built before the server-side check can already understand Reload.
    if let Err(why) = crate::service::check_reload(cfg, None) {
        let spec = LsSpec {
            live: true,
            limit: Some(1),
        };
        if crate::scheduler::live(cfg)
            || !matches!(listing(cfg,spec,Some(RACE)),Ok(Response::Listing(list)) if list.sessions.is_empty())
        {
            return if automatic { Ok(()) } else { Err(why) };
        }
    }
    let Some(previous) = crate::lock::daemon_identity(cfg) else {
        return if automatic {
            Ok(())
        } else {
            Err("cannot identify the running daemon".into())
        };
    };
    let reply = connect(cfg, None)
        .and_then(|stream| send_checked(stream, cfg, &Request::Reload, expected, reload_build))
        .and_then(|replies| {
            replies
                .deadline(RACE)
                .next()
                .transpose()?
                .ok_or_else(|| NO_ANSWER.into())
        });
    match reply {
        Ok(Response::Reloading) => {}
        // An older daemon can reject an unknown verb or simply close this connection.
        _ if automatic => return Ok(()),
        Ok(Response::Error { message, .. }) | Err(message) => return Err(message),
        _ => return Err("the daemon did not acknowledge reload".into()),
    }
    replacement::wait(cfg, start, previous)
}

mod replacement;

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

/// A connection for a client that is not the one replacing the daemon. The replacer locks before the old socket goes and
/// unlocks once the new one answers, so checking the lock after a refusal never starts a rival daemon.
fn connect_settled(cfg: &OrchConfig, start: Option<Starter<'_>>) -> Result<UnixStream, String> {
    if let Some(stream) = listening(cfg)? {
        return Ok(stream);
    }
    await_replacement(cfg)?;
    connect(cfg, start)
}

/// A connection to the daemon, or `None` when nothing listens.
fn listening(cfg: &OrchConfig) -> Result<Option<UnixStream>, String> {
    cfg.check_socket()?;
    match connect_socket(&cfg.socket()) {
        Ok(stream) => Ok(Some(stream)),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(None)
        }
        Err(err) => Err(sandboxed(cfg, &err)),
    }
}

/// A connection to the daemon, started with `start` when none listens.
fn connect(cfg: &OrchConfig, start: Option<Starter<'_>>) -> Result<UnixStream, String> {
    if let Some(stream) = listening(cfg)? {
        return Ok(stream);
    }
    let socket = cfg.socket();
    let Some(start) = start else {
        return Err(format!(
            "no ccm session daemon runs (nothing listens on {}); spawn or send to start one",
            socket.display()
        ));
    };
    start_and_connect(cfg, start())
}

fn start_and_connect(cfg: &OrchConfig, command: Command) -> Result<UnixStream, String> {
    let socket = cfg.socket();
    spawn_daemon(cfg, command)?;
    let mut last = None;
    let mut settled = false;
    let up = ccm_core::timing::poll_until(RACE, || {
        if let Ok(stream) = connect_socket(&socket) {
            last = Some(stream);
            return true;
        }
        // A service manager ignores a start while the old daemon's process, already off its lock, is still exiting. Ask
        // again once it is gone, and only once, so a daemon that keeps failing never exhausts systemd's start limit.
        if !settled && !crate::service::active(cfg) {
            settled = true;
            crate::service::start_installed(cfg).ok();
        }
        false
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
    if crate::service::start_installed(cfg)? {
        // A failed service start must never create a second daemon outside the managed service.
        return Ok(());
    }
    ccm_core::persist::private_dir(&cfg.state_dir)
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
    detach(&mut command);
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

pub(crate) fn detach(command: &mut Command) {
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
}

#[cfg(test)]
mod tests {
    use super::{auto_reload_build, relay_between};
    use crate::OrchConfig;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn auto_reload_build_tracks_installed_service_binary_not_caller() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = OrchConfig::in_dir(dir.path());
        cfg.build_id = "9.9.9-1-ffffffffffffffff".into();
        assert_eq!(
            auto_reload_build(&cfg).as_deref(),
            Some("9.9.9-1-ffffffffffffffff")
        );

        let svc_bin = dir.path().join("ccm-service-bin");
        std::fs::write(&svc_bin, b"service-binary").unwrap();
        let want = crate::config::build_id_for(&svc_bin).unwrap();

        #[cfg(target_os = "macos")]
        {
            let plist_dir = crate::service::macos::agent_dir(&cfg).unwrap();
            std::fs::create_dir_all(&plist_dir).unwrap();
            let plist =
                crate::service::macos::render(&svc_bin, &dir.path().join("daemon.log")).unwrap();
            std::fs::write(plist_dir.join(crate::service::macos::PLIST), plist).unwrap();
        }
        #[cfg(target_os = "linux")]
        {
            let unit_dir = crate::service::linux::unit_dir(&cfg).unwrap();
            std::fs::create_dir_all(&unit_dir).unwrap();
            let units = crate::service::linux::render(&svc_bin, None, None).unwrap();
            std::fs::write(unit_dir.join(crate::service::SERVICE), units.service).unwrap();
        }

        if cfg!(any(target_os = "macos", target_os = "linux")) {
            assert_eq!(auto_reload_build(&cfg).as_deref(), Some(want.as_str()));
            // Overriding roots bypasses the user service and falls back to caller's build_id.
            cfg.custom_roots = true;
            assert_eq!(
                auto_reload_build(&cfg).as_deref(),
                Some("9.9.9-1-ffffffffffffffff")
            );
        }
    }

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
