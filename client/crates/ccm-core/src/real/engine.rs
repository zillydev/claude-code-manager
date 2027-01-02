//! Machine lifetime and host event consumption. The sink runs under the driver lock and only queues and signals.
use super::{
    RealConfig,
    client::Shared,
    media::{self, MediaJob},
    poller,
    shared::Runtime,
    views,
    watch::Wake,
    worker::{self, Job, Title},
};
use crate::{DataPaths, Waker, driver::DriverFactory, hosts::Hosts, timing, util::lock};
use ccm_domain::{
    Command, Event, SessionId,
    backend::{ChatEvent, MetaCommand, chat::PromptId},
};
use std::collections::BTreeMap;
use std::sync::{
    Arc, Mutex,
    atomic::Ordering,
    mpsc::{self, Receiver, Sender},
};
use std::thread::JoinHandle;
use std::time::Instant;

/// What the hosts' sink queues for the engine to observe in order: their events, or a barrier answered once every batch
/// queued before it has been observed.
pub(super) enum HostBatch {
    Events(Vec<Event>),
    Barrier(Sender<()>),
}

impl HostBatch {
    /// Observes an events batch on `shared`, or answers a barrier now that every earlier batch is observed.
    fn observe(self, shared: &Arc<Shared>) {
        match self {
            HostBatch::Events(events) => shared.observe(events),
            HostBatch::Barrier(ack) => drop(ack.send(())),
        }
    }
}

pub struct HostEngine {
    pub(super) shared: Arc<Shared>,
    paths: DataPaths,
    pub(super) jobs: Sender<Job>,
    inbox: Mutex<Option<Receiver<HostBatch>>>,
    threads: Mutex<Vec<Thread>>,
}

pub(super) struct Work(Arc<Runtime>);
impl Drop for Work {
    fn drop(&mut self) {
        self.0.pending_work.fetch_sub(1, Ordering::SeqCst);
        (self.0.wake)();
    }
}

impl Shared {
    pub(super) fn work(&self) -> Work {
        self.pending_work.fetch_add(1, Ordering::SeqCst);
        Work(self.runtime.clone())
    }

    fn start_title(&self, id: &SessionId) -> bool {
        let mut titles = lock(&self.titles);
        let Some(state) = titles.get_mut(id) else { return false };
        if *state != Title::Armed {
            return false;
        }
        *state = Title::Asking;
        true
    }

    fn observe(self: &Arc<Self>, events: Vec<Event>) {
        let mut keys = events.iter().any(|e| matches!(e, Event::SessionRekeyed { .. })).then(|| lock(&self.composer_keys));
        self.watch.observe(&events);
        for event in &events {
            match event {
                Event::SessionRekeyed { from, to } => {
                    self.rekey_read(from, to);
                    if let Err(e) = self.parents.rekey(from.as_str(), to.as_str()) {
                        self.failed("rekey spawn parent", e.to_string());
                    }
                    if let Err(e) = self.media.rekey_session(from, to) {
                        eprintln!("ccm-core: rekeying media {from} -> {to}: {e}");
                    }
                    if let Some(keys) = keys.as_mut() {
                        keys.insert(from.to_string(), to.to_string());
                    }
                    // SessionRekeyed moves the client's optimistic document too. A Composer reply here
                    // would acknowledge an unrelated draft which may still be waiting on the worker.
                    if let Err(e) = self.composer.rekey(from, to, self.now_ms()) {
                        self.failed("composer", e.to_string());
                    }
                    let mut armed = lock(&self.titles);
                    if let Some(title) = armed.remove(from) {
                        armed.insert(to.clone(), title);
                    }
                    drop(armed);
                    self.handle(Command::Meta(MetaCommand::Rekey { from: from.clone(), to: to.clone() }));
                }
                Event::Chat(env) if views::ends_stream(&env.event) => {
                    self.views.refresh(&env.session);
                    for client in self.attached() {
                        client.views.refresh(&env.session);
                    }
                    if matches!(env.event, ChatEvent::TurnEnded { local: false, .. } | ChatEvent::Exit { .. }) {
                        self.media_jobs.send(MediaJob::CaptureSession(env.session.clone())).ok();
                    }
                    if matches!(env.event, ChatEvent::TurnEnded { local: false, .. }) && self.start_title(&env.session) {
                        self.regenerate_title(env.session.clone(), None, true);
                    }
                }
                Event::Chat(env) => {
                    if let ChatEvent::Named { name } = &env.event {
                        self.name_workspace_of(&env.session, name);
                    }
                }
                _ => {}
            }
        }
        self.push(events);
        let rekeyed = keys.is_some();
        drop(keys);
        if rekeyed {
            self.refresh(false);
        }
    }
}

struct Thread {
    handle: JoinHandle<()>,
    done: Receiver<()>,
}

impl HostEngine {
    pub fn daemon(config: RealConfig, factory: Option<Arc<dyn DriverFactory>>, owner: &str, wake: Waker) -> Result<Self, String> {
        Self::start(config, factory, owner, Some(wake))
    }

    pub(super) fn start(
        config: RealConfig,
        factory: Option<Arc<dyn DriverFactory>>,
        owner: &str,
        waker: Option<Waker>,
    ) -> Result<Self, String> {
        if let Err(e) = crate::persist::private_dir(config.config_dir.path()) {
            eprintln!("ccm-core: closing {} to other accounts: {e}", config.config_dir.path().display());
        }
        let daemon = waker.is_some();
        let signal = waker.unwrap_or_else(|| Arc::new(|| {}));
        let (tx, inbox) = mpsc::channel();
        let paths =
            DataPaths { config_dir: config.config_dir.path().to_path_buf(), status_file: config.config_dir.status_json(config.dev_build) };
        let interval = config.poll_interval;
        let (wake, wakes) = mpsc::channel();
        let (media_tx, media_rx) = mpsc::channel();
        let shared = Arc::new(Shared::new(config, wake, tx, media_tx, factory, owner, signal));
        let (jobs, queue) = mpsc::channel();
        let threads = vec![];
        let inbox = if daemon {
            shared.init();
            Some(inbox)
        } else {
            // A driver's final exit may follow shutdown. Observe until the backend itself drops.
            let weak = Arc::downgrade(&shared);
            crate::util::thread("ccm-events", move || {
                for batch in inbox {
                    let Some(s) = weak.upgrade() else { break };
                    batch.observe(&s);
                }
            })
            .map_err(|e| e.to_string())?;
            None
        };
        let engine = Self { shared, paths, jobs, inbox: Mutex::new(inbox), threads: Mutex::new(threads) };
        let worker = spawn("ccm-worker", &engine.shared, move |s, done| {
            if !daemon {
                s.init();
            }
            worker::run(s, &queue, done)
        })?;
        lock(&engine.threads).push(worker);
        let poller = spawn("ccm-poller", &engine.shared, move |s, done| poller::run(s, &wakes, interval, done))?;
        lock(&engine.threads).push(poller);
        let media_thread = spawn("ccm-media", &engine.shared, move |s, done| media::run(s, &media_rx, done))?;
        lock(&engine.threads).push(media_thread);
        Ok(engine)
    }

    pub fn hosts(&self) -> &Hosts {
        &self.shared.hosts
    }
    pub fn paths(&self) -> &DataPaths {
        &self.paths
    }
    pub fn record_spawn_parents(&self, pairs: impl IntoIterator<Item = (impl AsRef<str>, impl AsRef<str>)>) -> std::io::Result<()> {
        self.shared.parents.record_many(pairs)?;
        self.shared.refresh(false);
        Ok(())
    }

    pub fn rekey_spawn_parent(&self, from: &str, to: &str) -> std::io::Result<()> {
        self.shared.parents.rekey(from, to)?;
        self.shared.refresh(false);
        Ok(())
    }

    pub fn pending(&self) -> bool {
        self.shared.pending_work.load(Ordering::SeqCst) > 0
    }
    pub fn viewed(&self) -> BTreeMap<SessionId, i64> {
        lock(&self.shared.status).last_viewed.clone()
    }
    pub fn viewed_update(&self) -> Option<BTreeMap<SessionId, i64>> {
        let mut status = lock(&self.shared.status);
        std::mem::take(&mut status.dirty).then(|| status.last_viewed.clone())
    }

    pub fn acknowledge(&self, session: &SessionId, prompts: &[PromptId]) -> std::io::Result<()> {
        self.shared.returned.acknowledge(session, prompts)
    }
    pub fn drain(&self) -> Vec<Event> {
        let batches: Vec<_> = lock(&self.inbox).iter().flat_map(|rx| rx.try_iter()).collect();
        for batch in batches {
            batch.observe(&self.shared);
        }
        self.shared.outbox.drain()
    }

    pub(crate) fn detach_local(&self) {
        self.jobs.send(Job::Detach).ok();
    }

    pub fn stop_sessions(&self, sessions: &[SessionId]) -> Result<(), String> {
        for session in sessions {
            self.hosts().handle(Command::Chat {
                session: session.clone(),
                window: String::new(),
                command: ccm_domain::backend::ChatCommand::Close { force: true },
            });
        }
        let remaining = self.shared.hosts.wait_gone(sessions, Instant::now() + timing::HOST_END);
        if remaining.is_empty() { Ok(()) } else { Err(format!("hosts still closing: {remaining:?}")) }
    }

    pub fn publish_status(&self) {
        self.shared.publish(&self.shared.rows(), &self.shared.resurface());
    }

    /// Freeze publication before detach so the outgoing daemon never publishes an empty host list.
    pub fn detach_for_reload(&self) {
        if self.shared.stopping.swap(true, Ordering::SeqCst) {
            return;
        }
        lock(&self.shared.status).done = true;
        self.jobs.send(Job::Stop).ok();
        self.shared.media_jobs.send(MediaJob::Stop).ok();
        self.shared.watch.wake(Wake::Stop);
        self.shared.hosts.detach_for_reload();
    }

    pub fn shutdown(&self) -> bool {
        if self.shared.stopping.swap(true, Ordering::SeqCst) {
            return false;
        }
        let deadline = Instant::now() + timing::EXIT_AFTER_FLUSH;
        self.jobs.send(Job::Stop).ok();
        self.shared.media_jobs.send(MediaJob::Stop).ok();
        self.shared.watch.wake(Wake::Stop);
        self.shared.views.close_all();
        self.shared.hosts.shutdown();
        let threads = std::mem::take(&mut *lock(&self.threads));
        for thread in threads {
            // One still busy past the deadline (a long find) is left to end with the process.
            if thread.done.recv_timeout(deadline.saturating_duration_since(Instant::now())).is_ok() {
                thread.handle.join().ok();
            }
        }
        self.shared.unpublish();
        true
    }
}

fn spawn(name: &str, shared: &Arc<Shared>, run: impl FnOnce(&Arc<Shared>, &Sender<()>) + Send + 'static) -> Result<Thread, String> {
    let (done, said) = mpsc::channel();
    let shared = Arc::clone(shared);
    let handle = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || run(&shared, &done))
        .map_err(|e| format!("could not start the backend's {name} thread: {e}"))?;
    Ok(Thread { handle, done: said })
}

impl Drop for HostEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests;
