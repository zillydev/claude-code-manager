//! A scripted `DriverFactory`: each start hands the test a `Scripted` host whose sink the test speaks through and whose
//! inputs it reads. Nothing runs on its own: every event is one the test sends, so every step is deterministic. An Agy
//! host is wrapped in `Reconciled` as a real one is, so the test speaks agy's wire and the hosts hear it reconciled.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};

use ccm_core::agy::Reconciled;
use ccm_core::driver::{ChatDriver, DriverError, DriverFactory, DriverInput, DriverSpec, ProbeDone, Sink};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatEvent, ChatInfo, HostExit};

use crate::NEVER;

/// What a driver's `close` runs before the CLI ends.
type OnClose = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

/// What a driver's `sync_before_disk_delta` runs.
type OnSync = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

/// One scripted CLI as the test sees it.
#[derive(Clone)]
pub struct Scripted {
    pub provider: Provider,
    pub spec: DriverSpec,
    sink: Sink,
    inputs: Arc<Mutex<Vec<DriverInput>>>,
    closed: Arc<AtomicBool>,
    woken: Arc<AtomicUsize>,
    /// Inputs of this kind fail with `Unsupported`, as a CLI that cannot take them.
    pub refuse_answers: Arc<AtomicBool>,
    on_close: OnClose,
    on_sync: OnSync,
}

impl Scripted {
    /// `sync_before_disk_delta` runs `hook`.
    pub fn on_sync(&self, hook: impl Fn() + Send + 'static) {
        *self.on_sync.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(hook));
    }

    /// `close` runs `hook` first: a CLI slow to honour SIGTERM blocks in it.
    pub fn on_close(&self, hook: impl FnOnce() + Send + 'static) {
        *self.on_close.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(hook));
    }

    /// The CLI says `event`.
    pub fn say(&self, event: ChatEvent) {
        (self.sink)(event);
    }

    /// The CLI dies on its own.
    pub fn crash(&self) {
        self.say(ChatEvent::Exit { exit: exit(false) });
    }

    /// Every input the host wrote so far, oldest first.
    pub fn inputs(&self) -> Vec<DriverInput> {
        self.inputs.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The prompts written so far: `(text, written behind a running turn)`.
    pub fn prompts(&self) -> Vec<(String, bool)> {
        let prompts = self.inputs().into_iter().filter_map(|i| match i {
            DriverInput::Prompt { text, place, .. } => Some((text, !place.starts_turn())),
            _ => None,
        });
        prompts.collect()
    }

    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// How many times it was told of a prompt that waits for the turn's end.
    pub fn woken(&self) -> usize {
        self.woken.load(Ordering::SeqCst)
    }
}

pub fn exit(closed: bool) -> HostExit {
    HostExit {
        code: Some(if closed { 0 } else { 1 }),
        stderr_tail: Vec::new(),
        closed,
        at_start: false,
        during_turn: false,
        spawn_failed: false,
    }
}

/// A probe the factory was asked for, which the test answers.
pub type Asked = (Provider, DriverSpec, ProbeDone);

/// Hands every started host to the test, in start order, and keeps every probe for the test to answer.
pub struct Factory {
    started: Mutex<mpsc::Sender<Scripted>>,
    /// A start fails with this text while it is set.
    pub fail: Mutex<Option<String>>,
    probes: Mutex<Vec<Asked>>,
}

impl Factory {
    pub fn new() -> (Arc<Factory>, mpsc::Receiver<Scripted>) {
        let (tx, rx) = mpsc::channel();
        (Arc::new(Factory { started: Mutex::new(tx), fail: Mutex::new(None), probes: Mutex::new(Vec::new()) }), rx)
    }

    /// The probes asked and not yet answered, oldest first.
    pub fn probes(&self) -> Vec<(Provider, DriverSpec)> {
        self.probes.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(p, s, _)| (*p, s.clone())).collect()
    }

    /// Answers the oldest probe still waiting with `answer`.
    pub fn answer(&self, answer: Result<ChatInfo, DriverError>) {
        let mut probes = self.probes.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(!probes.is_empty(), "no probe waits");
        let (_, _, done) = probes.remove(0);
        drop(probes);
        done(answer);
    }
}

impl Factory {
    /// A scripted CLI speaking through `sink`, handed to the test.
    fn scripted(&self, provider: Provider, spec: DriverSpec, sink: Sink) -> Box<dyn ChatDriver> {
        let inputs = Arc::new(Mutex::new(Vec::new()));
        let (closed, refuse_answers) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (on_close, on_sync): (OnClose, OnSync) = (Arc::default(), Arc::default());
        let host = Scripted {
            provider,
            spec,
            sink: Arc::clone(&sink),
            inputs: Arc::clone(&inputs),
            closed: Arc::clone(&closed),
            woken: Arc::default(),
            refuse_answers,
            on_close: Arc::clone(&on_close),
            on_sync: Arc::clone(&on_sync),
        };
        let (refuse_answers, woken) = (Arc::clone(&host.refuse_answers), Arc::clone(&host.woken));
        self.started.lock().unwrap_or_else(PoisonError::into_inner).send(host).ok();
        Box::new(Driver { provider, sink, inputs, closed, woken, refuse_answers, on_close, on_sync })
    }
}

impl DriverFactory for Factory {
    fn start(&self, provider: Provider, spec: DriverSpec, sink: Sink) -> Result<Box<dyn ChatDriver>, DriverError> {
        if let Some(why) = self.fail.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            return Err(DriverError::Spawn(why));
        }
        match provider {
            Provider::Agy => Ok(Box::new(Reconciled::wrap(spec, sink, |spec, sink| Ok(self.scripted(provider, spec, sink)))?)),
            Provider::Claude | Provider::Codex | Provider::OpenCode => Ok(self.scripted(provider, spec, sink)),
        }
    }

    fn probe(&self, provider: Provider, spec: DriverSpec, done: ProbeDone) {
        self.probes.lock().unwrap_or_else(PoisonError::into_inner).push((provider, spec, done));
    }
}

struct Driver {
    provider: Provider,
    sink: Sink,
    inputs: Arc<Mutex<Vec<DriverInput>>>,
    closed: Arc<AtomicBool>,
    woken: Arc<AtomicUsize>,
    refuse_answers: Arc<AtomicBool>,
    on_close: OnClose,
    on_sync: OnSync,
}

impl ChatDriver for Driver {
    fn provider(&self) -> Provider {
        self.provider
    }

    fn input(&self, input: DriverInput) -> Result<(), DriverError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(DriverError::Gone);
        }
        if matches!(input, DriverInput::Answer { .. }) && self.refuse_answers.load(Ordering::SeqCst) {
            return Err(DriverError::Unsupported("no such request".into()));
        }
        self.inputs.lock().unwrap_or_else(PoisonError::into_inner).push(input);
        Ok(())
    }

    /// As a real driver: the CLI ends, then its `Exit` says the client closed it.
    fn close(&self) {
        let hook = self.on_close.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(hook) = hook {
            hook();
        }
        if !self.closed.swap(true, Ordering::SeqCst) {
            (self.sink)(ChatEvent::Exit { exit: exit(true) });
        }
    }

    fn pgid(&self) -> Option<i32> {
        None
    }

    fn wake(&self) {
        self.woken.fetch_add(1, Ordering::SeqCst);
    }

    fn sync_before_disk_delta(&self) {
        if let Some(hook) = self.on_sync.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            hook();
        }
    }
}

/// The next host the factory started.
pub fn next(started: &mpsc::Receiver<Scripted>) -> Scripted {
    started.recv_timeout(NEVER).unwrap_or_else(|e| panic!("no host started: {e}"))
}
