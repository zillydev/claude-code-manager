use super::log::Log;
use super::*;
use crate::power::Assertion;
use claude_code_manager_core::{automations::plan::Phase, registry::RegistryStore};
use std::{
    io::Read,
    os::unix::{fs::PermissionsExt, net::UnixListener, process::ExitStatusExt},
    process::ExitStatus,
    sync::mpsc,
    time::Instant,
};

enum Event {
    Command(UnixStream, RunRequest),
    Ended(ExitStatus),
}

fn accept(listener: UnixListener, tx: mpsc::Sender<Event>, ctx: Attempt) {
    for stream in listener.incoming().flatten() {
        if local::verify_peer(&stream).is_err() {
            continue;
        }
        let input = tx.clone();
        let expected = ctx.clone();
        crate::util::thread("ccm-run-input", move || {
            stream.set_write_timeout(Some(Duration::from_secs(1))).ok();
            stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
            let Ok(RunRequest::Attach { protocol: RUN_PROTOCOL, attempt }) = framing::read(&stream) else { return };
            if attempt != expected {
                return;
            }
            let first = RunRequest::Attach { protocol: RUN_PROTOCOL, attempt };
            let Ok(writer) = stream.try_clone() else { return };
            if input.send(Event::Command(writer, first)).is_err() {
                return;
            }
            stream.set_read_timeout(None).ok();
            while let Ok(request) = framing::read(&stream) {
                if matches!(request, RunRequest::Attach { .. } | RunRequest::Detach) {
                    break;
                }
                let Ok(writer) = stream.try_clone() else { return };
                if input.send(Event::Command(writer, request)).is_err() {
                    break;
                }
            }
        })
        .ok();
    }
}

pub fn serve(input: impl Read) -> io::Result<()> {
    let launch: Launch = serde_json::from_reader(input)?;
    // SAFETY: only the standalone helper changes its own session.
    if unsafe { libc::getsid(0) != libc::getpid() && libc::setsid() < 0 } {
        return Err(io::Error::last_os_error());
    }
    let ctx = &launch.attempt;
    let id = Uuid::parse_str(&ctx.automation_id).map_err(io::Error::other)?;
    let run = Uuid::parse_str(&ctx.run_id).map_err(io::Error::other)?;
    let files = Files::new(&launch.config, &launch.runtime, id, run, ctx.attempt);
    fs::create_dir_all(parent(&files.lock)?)?;
    let held = File::options().create(true).truncate(false).write(true).open(&files.lock)?;
    held.try_lock().map_err(io::Error::other)?;
    held.set_len(0)?;
    serde_json::to_writer(&held, &Identity::capture(std::process::id() as i32)?)?;
    held.sync_data()?;
    if files.marker.try_exists()? || files.exit.try_exists()? {
        return Err(io::Error::other("attempt already launched"));
    }
    let store = RegistryStore::new(&launch.config);
    let data = store.automations().load().map_err(io::Error::other)?;
    let active = data
        .automations
        .get(&id)
        .and_then(|r| r.active.as_ref())
        .filter(|a| matches_attempt(a, ctx) && a.phase == Phase::Pending)
        .ok_or_else(|| io::Error::other("stale run attempt"))?;
    #[cfg(debug_assertions)]
    if launch.controlled {
        super::checkpoint(&launch.runtime, "locked");
    }
    let mut receipt = Receipt { attempt: ctx.clone(), code: None, signal: None, timed_out: false, error: None };
    let mut peer = None;
    if let Err(e) = execute(&launch, &files, &store, id, active, &mut receipt, &mut peer) {
        receipt.error = Some(e.to_string());
    }
    publish(&files.exit, &receipt)?;
    #[cfg(debug_assertions)]
    if launch.controlled {
        super::checkpoint(&launch.runtime, "receipt");
    }
    if let Some(stream) = peer {
        framing::write(&stream, &RunResponse::Exited(receipt)).ok();
    }
    fs::remove_file(&files.socket).ok();
    Ok(())
}

fn execute(
    launch: &Launch,
    files: &Files,
    store: &RegistryStore,
    id: Uuid,
    active: &Active,
    receipt: &mut Receipt,
    peer: &mut Option<UnixStream>,
) -> io::Result<()> {
    let ctx = &launch.attempt;
    let reg = store.load().map_err(io::Error::other)?;
    let workspace = reg.workspaces.get(&id).ok_or_else(|| io::Error::other("missing automation workspace"))?;
    let cfg = &active.config.config;
    let (program, args) = cfg.command.split_first().ok_or_else(|| io::Error::other("empty command"))?;
    let mut command = Command::new(program);
    command.args(args).current_dir(&workspace.path).env_clear().envs(launch.env.iter().cloned()).envs(ctx.env());
    if let Some(name) = active.slot.as_ref().and_then(|s| s.name.as_deref()).or(active.manual_slot.as_deref()) {
        command.env(ccm_domain::backend::run::SLOT, name);
    }
    local::prepare_runtime(parent(&files.socket)?)?;
    fs::remove_file(&files.socket).ok();
    let listener = shim::bind_socket(&files.socket)?;
    fs::set_permissions(&files.socket, fs::Permissions::from_mode(0o600))?;
    fs::create_dir_all(parent(&files.log)?)?;
    let log = Log::new(File::create(&files.log)?);
    let (tx, rx) = mpsc::channel();
    let end = tx.clone();
    let mut budget = Budget::new(cfg.policy.timeout_ms, cfg.policy.prevent_sleep, launch.controlled);
    let child = process::ChildGroup::spawn_checked(
        command,
        |group| {
            let marker = Marker { supervisor: Identity::capture(std::process::id() as i32)?, group: Identity::capture(group)? };
            store
                .automations()
                .admitted(id, |record| {
                    let a = record
                        .active
                        .as_mut()
                        .filter(|a| matches_attempt(a, ctx) && a.phase == Phase::Pending)
                        .ok_or_else(|| io::Error::other("attempt fenced"))?;
                    publish(&files.marker, &marker)?;
                    a.start()
                })
                .map_err(io::Error::other)?;
            #[cfg(debug_assertions)]
            if launch.controlled {
                super::checkpoint(&launch.runtime, "marker");
            }
            Ok(())
        },
        move |status| {
            end.send(Event::Ended(status)).ok();
        },
    )?;
    drop(child.stdin);
    let (done, drained) = mpsc::channel();
    Log::drain(log.clone(), "stdout", child.stdout, done.clone())?;
    Log::drain(log, "stderr", child.stderr, done)?;
    let expected = ctx.clone();
    crate::util::thread("ccm-run-accept", move || accept(listener, tx, expected))?;
    writeln!(io::stdout(), "ccm-run: ready").ok();
    io::stdout().flush().ok();
    let status = loop {
        budget.tick();
        if budget.left.is_zero() {
            receipt.timed_out = true;
            break child.group.terminate();
        }
        let event = if budget.parked || budget.controlled {
            rx.recv().ok()
        } else {
            match rx.recv_timeout(budget.left) {
                Ok(e) => Some(e),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => None,
            }
        };
        budget.tick();
        match event {
            Some(Event::Ended(status)) => break Some(status),
            Some(Event::Command(stream, cmd)) => {
                let reply = match cmd {
                    RunRequest::Attach { protocol, attempt } => {
                        if protocol != RUN_PROTOCOL || attempt != *ctx {
                            continue;
                        }
                        *peer = stream.try_clone().ok();
                        budget.hello(ctx)
                    }
                    RunRequest::SetParked(parked) => {
                        budget.park(parked);
                        RunResponse::Parked(parked)
                    }
                    RunRequest::Cancel => {
                        framing::write(&stream, &RunResponse::Canceling).ok();
                        break child.group.terminate();
                    }
                    #[cfg(debug_assertions)]
                    RunRequest::Advance(ms) if budget.controlled => {
                        if !budget.parked {
                            budget.left = budget.left.saturating_sub(Duration::from_millis(ms));
                        }
                        budget.hello(ctx)
                    }
                    _ => continue,
                };
                framing::write(&stream, &reply).ok();
            }
            None => return Err(io::Error::other("supervisor input closed")),
        }
    };
    drop(budget);
    for _ in 0..2 {
        drained.recv_timeout(crate::timing::PIPE_DRAIN).ok();
    }
    let status = status.ok_or_else(|| io::Error::other("script group did not exit"))?;
    receipt.code = status.code();
    receipt.signal = status.signal();
    Ok(())
}

struct Budget {
    left: Duration,
    last: Instant,
    parked: bool,
    prevent: bool,
    controlled: bool,
    held: Option<Assertion>,
}
impl Budget {
    fn new(ms: i64, prevent: bool, controlled: bool) -> Self {
        let mut b = Self {
            left: Duration::from_millis(ms.max(0) as u64),
            last: Instant::now(),
            parked: true,
            prevent,
            controlled: controlled && cfg!(debug_assertions),
            held: None,
        };
        b.park(false);
        b
    }
    fn tick(&mut self) {
        let now = Instant::now();
        if !self.parked && !self.controlled {
            self.left = self.left.saturating_sub(now.duration_since(self.last));
        }
        self.last = now;
    }
    fn park(&mut self, parked: bool) {
        if self.parked == parked {
            return;
        }
        self.parked = parked;
        self.held = if self.prevent && !parked && !self.controlled { Assertion::acquire() } else { None };
    }
    fn hello(&self, ctx: &Attempt) -> RunResponse {
        RunResponse::Hello {
            protocol: RUN_PROTOCOL,
            attempt: ctx.clone(),
            parked: self.parked,
            awake_remaining_ms: self.left.as_millis() as u64,
        }
    }
}
