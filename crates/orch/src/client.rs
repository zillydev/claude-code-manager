//! A client of the daemon: connects to its socket (starting it when absent and the verb may), checks the daemon's
//! build, sends one request and reads its response lines. A socket an OS sandbox will not let this process reach fails
//! at once with why, rather than starting a daemon that could not serve it either.

use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::config::OrchConfig;
use crate::protocol::{Envelope, Request, Response, line};

/// What a daemon prints on stdout once its socket is up, or instead when it could not start.
pub const READY: &str = "ccm-daemon: ready";
pub const FAILED: &str = "ccm-daemon: error: ";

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
    let mut stream = connect(cfg, start)?;
    if let Some(start) = start {
        let hello = roundtrip(&mut stream, cfg, &Request::Hello)?;
        if let Some(Response::Hello {
            build, busy: false, ..
        }) = hello
            && build != cfg.build_id
        {
            drop(stream);
            if !crate::lock::await_exit(cfg, RETIRE) {
                return Err(format!(
                    "the daemon of build {build} did not exit to make way for {}",
                    cfg.build_id
                ));
            }
            stream = connect(cfg, Some(start))?;
        } else {
            stream = connect(cfg, Some(start))?;
        }
    }
    send(stream, cfg, request)
}

fn send(mut stream: UnixStream, cfg: &OrchConfig, request: &Request) -> Result<Responses, String> {
    let envelope = Envelope {
        build: cfg.build_id.clone(),
        request: request.clone(),
    };
    writeln!(stream, "{}", line(&envelope)).map_err(|e| format!("writing to the daemon: {e}"))?;
    Ok(Responses {
        reader: BufReader::new(stream),
    })
}

/// One request and its first response line.
fn roundtrip(
    stream: &mut UnixStream,
    cfg: &OrchConfig,
    request: &Request,
) -> Result<Option<Response>, String> {
    let copy = stream
        .try_clone()
        .map_err(|e| format!("the daemon's socket: {e}"))?;
    send(copy, cfg, request)?.next().transpose()
}

/// Whether a daemon listens now; an error when this process may not even ask (a sandbox).
pub fn running(cfg: &OrchConfig) -> Result<bool, String> {
    match UnixStream::connect(cfg.socket()) {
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
    match UnixStream::connect(&socket) {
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
    let up = ccm_core::timing::poll_until(RACE, || match UnixStream::connect(&socket) {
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

/// Starts `command` as a daemon detached from this process: its own process group, no stdin, stderr appended to
/// `<state>/daemon.log`, and an environment without a Claude Code session's markers or this caller's own session, so
/// no worker ever acts as the caller's child. Returns once it said it is ready (or that another daemon won the race).
pub fn spawn_daemon(cfg: &OrchConfig, mut command: Command) -> Result<(), String> {
    std::fs::create_dir_all(&cfg.state_dir)
        .map_err(|e| format!("could not make {}: {e}", cfg.state_dir.display()))?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(cfg.state_dir.join("daemon.log"))
        .map_err(|e| format!("the daemon's log: {e}"))?;
    let set: Vec<String> = command
        .get_envs()
        .filter_map(|(k, _)| k.to_str().map(str::to_owned))
        .collect();
    let inherited = std::env::vars_os()
        .filter_map(|(k, _)| k.into_string().ok())
        .chain(set);
    for key in ccm_core::real::scrubbed(inherited)
        .iter()
        .map(String::as_str)
        .chain([crate::machine::SESSION_ENV, crate::machine::PARENT_ENV])
    {
        command.env_remove(key);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(log))
        .process_group(0);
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
            return if why.contains("another daemon already serves") {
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
