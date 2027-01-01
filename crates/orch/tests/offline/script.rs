//! A scripted `DriverFactory`: every host the daemon starts is handed to the test, which speaks for its CLI (`say`) and
//! reads what the hosts wrote to it (`inputs`). Nothing runs on its own, so every step is one the test took.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};

use ccm_core::agy::Reconciled;
use ccm_core::driver::{
    ChatDriver, DriverError, DriverFactory, DriverInput, DriverSpec, NativeCall, NativeDone,
    Placement, Sink,
};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatEvent, ChatInfo, HostExit, PromptStage, RunState};

use crate::NEVER;

#[derive(Clone)]
pub struct Scripted {
    pub provider: Provider,
    pub spec: DriverSpec,
    sink: Sink,
    inputs: Arc<Mutex<Vec<DriverInput>>>,
    closed: Arc<AtomicBool>,
    closes: Arc<(Mutex<bool>, Condvar)>,
    exit_gate: Arc<Mutex<Option<mpsc::Receiver<()>>>>,
}

impl Scripted {
    pub fn hold_exit(&self) -> mpsc::Sender<()> {
        let (release, gate) = mpsc::channel();
        *self
            .exit_gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(gate);
        release
    }

    /// Blocks until the hosts ended this CLI (a close, the idle TTL, a stop's escalation).
    pub fn await_closed(&self) {
        let (closed, changed) = &*self.closes;
        let guard = closed.lock().unwrap_or_else(PoisonError::into_inner);
        let (guard, _) = changed
            .wait_timeout_while(guard, NEVER, |closed| !*closed)
            .unwrap_or_else(PoisonError::into_inner);
        assert!(*guard, "the CLI was never closed");
    }

    pub fn say(&self, event: ChatEvent) {
        (self.sink)(event);
    }

    /// The handshake: the CLI's `Info` (naming `native` as its own id, Agy and Codex style) and its first turn running.
    pub fn handshake(&self, native: Option<&str>) {
        let session = native
            .map(|n| ccm_domain::session::SessionId::new(n).unwrap_or_else(|e| panic!("{e}")));
        // Agy steers mid-turn from 1.5 on, as the installed one does.
        let version = (self.provider == Provider::Agy).then(|| "1.5.29".to_owned());
        self.say(ChatEvent::Info {
            info: ChatInfo {
                provider: self.provider,
                session,
                version,
                ..ChatInfo::default()
            },
        });
        self.say(ChatEvent::Run {
            run: RunState::Running,
        });
        self.stage_all(PromptStage::Started);
    }

    /// The turn ends: every prompt it took is answered.
    pub fn turn_ended(&self, text: &str) {
        self.stage_all(PromptStage::Completed);
        self.say(ChatEvent::TurnEnded {
            ok: true,
            interrupted: false,
            local: false,
            text: Some(text.into()),
        });
        self.say(ChatEvent::Run {
            run: RunState::Idle,
        });
    }

    /// Every prompt the CLI was given takes the stage `stage` (Claude's and Codex's queue says `Queued`).
    pub fn stage_all(&self, stage: PromptStage) {
        for input in self.inputs() {
            if let DriverInput::Prompt { prompt, .. } = input {
                self.say(ChatEvent::Prompt { prompt, stage });
            }
        }
    }

    /// The CLI dies on its own.
    pub fn crash(&self) {
        self.exit();
    }

    fn exit(&self) {
        let closed = self.closed.load(Ordering::SeqCst);
        let exit = HostExit {
            code: Some(0),
            stderr_tail: Vec::new(),
            closed,
            at_start: false,
            during_turn: false,
            spawn_failed: false,
        };
        self.say(ChatEvent::Exit { exit });
    }

    pub fn inputs(&self) -> Vec<DriverInput> {
        self.inputs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The prompts written so far: `(text, written behind a running turn)`.
    pub fn prompts(&self) -> Vec<(String, bool)> {
        let places = self.places().into_iter();
        places
            .map(|(text, place)| (text, !place.starts_turn()))
            .collect()
    }

    /// The prompts written so far and where each went.
    pub fn places(&self) -> Vec<(String, Placement)> {
        let prompts = self.inputs().into_iter().filter_map(|i| {
            if let DriverInput::Prompt { text, place, .. } = i {
                Some((text, place))
            } else {
                None
            }
        });
        prompts.collect()
    }

    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

type Native = Box<dyn Fn(NativeCall, DriverSpec) -> Result<NativeDone, DriverError> + Send + Sync>;

pub struct Factory {
    started: Mutex<mpsc::Sender<Scripted>>,
    /// What a CLI answers a fork or an archive that it makes itself.
    pub native: Mutex<Option<Native>>,
}

impl Factory {
    pub fn new() -> (Arc<Factory>, mpsc::Receiver<Scripted>) {
        let (tx, rx) = mpsc::channel();
        (
            Arc::new(Factory {
                started: Mutex::new(tx),
                native: Mutex::default(),
            }),
            rx,
        )
    }
}

pub fn next(started: &mpsc::Receiver<Scripted>) -> Scripted {
    started
        .recv_timeout(NEVER)
        .unwrap_or_else(|e| panic!("no host started: {e}"))
}

impl DriverFactory for Factory {
    fn start(
        &self,
        provider: Provider,
        spec: DriverSpec,
        sink: Sink,
    ) -> Result<Box<dyn ChatDriver>, DriverError> {
        if provider == Provider::Agy {
            return Ok(Box::new(Reconciled::wrap(spec, sink, |spec, sink| {
                Ok(self.scripted(provider, spec, sink))
            })?));
        }
        Ok(self.scripted(provider, spec, sink))
    }

    fn native(
        &self,
        _provider: Provider,
        spec: DriverSpec,
        call: NativeCall,
    ) -> Result<NativeDone, DriverError> {
        let native = self.native.lock().unwrap_or_else(PoisonError::into_inner);
        let answer = native
            .as_ref()
            .unwrap_or_else(|| panic!("unasked: {call:?}"));
        answer(call, spec)
    }
}

impl Factory {
    fn scripted(&self, provider: Provider, spec: DriverSpec, sink: Sink) -> Box<dyn ChatDriver> {
        let inputs = Arc::new(Mutex::new(Vec::new()));
        let closed = Arc::new(AtomicBool::new(false));
        let closes = Arc::new((Mutex::new(false), Condvar::new()));
        let host = Scripted {
            provider,
            spec,
            sink,
            inputs: Arc::clone(&inputs),
            closed: Arc::clone(&closed),
            closes,
            exit_gate: Arc::default(),
        };
        self.started
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(host.clone())
            .ok();
        Box::new(Driver {
            provider,
            inputs,
            closed,
            host,
        })
    }
}

struct Driver {
    provider: Provider,
    inputs: Arc<Mutex<Vec<DriverInput>>>,
    closed: Arc<AtomicBool>,
    host: Scripted,
}

impl ChatDriver for Driver {
    fn provider(&self) -> Provider {
        self.provider
    }

    fn input(&self, input: DriverInput) -> Result<(), DriverError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(DriverError::Gone);
        }
        self.inputs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(input);
        Ok(())
    }

    /// Ends the CLI as a real driver's close does: its `Exit` (closed) follows.
    fn close(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            let gate = self
                .host
                .exit_gate
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(gate) = gate {
                gate.recv_timeout(NEVER).ok();
            }
            self.host.exit();
            let (closed, changed) = &*self.host.closes;
            *closed.lock().unwrap_or_else(PoisonError::into_inner) = true;
            changed.notify_all();
        }
    }

    fn pgid(&self) -> Option<i32> {
        None
    }
}
