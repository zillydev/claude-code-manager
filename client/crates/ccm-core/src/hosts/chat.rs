//! `Command::NewSession`, `Command::Chat` and the quit: what a window asks of a session's host.

use std::path::PathBuf;
use std::sync::Arc;

use ccm_domain::Event;
use ccm_domain::backend::chat::{
    ChatCommand, ChatEvent, ChatSnapshot, HostExit, ImageAttachment, PromptId, ReturnedPrompt, STOP_TASK, SendMode,
};
use ccm_domain::backend::request::RequestAnswer;
use ccm_domain::machines::focus::RouterInput;
use ccm_domain::machines::host::Claim;
use ccm_domain::machines::queue::{QueueInput, Stage};
use ccm_domain::machines::request::{LockEffect, LockInput};
use ccm_domain::session::{Provider, SessionId};
use ccm_domain::window::WindowKey;

use super::Minted;
use super::session::Session;
use super::step::Step;
use crate::driver::{ChatDriver, DriverError, DriverInput, Sink};
use crate::util::now_ms;

/// Why a Close without `force` is refused.
pub const CLOSE_REFUSED: &str = "The session is waiting for your answer.";
/// Why a Send (or a setting) to a new session no `SetProvider` named a provider for is refused.
pub const NO_PROVIDER: &str = "no provider chosen";
/// Why a `SetProvider` is refused.
pub const PROVIDER_FIXED: &str = "only a new session that has never run takes a provider";

impl Step<'_> {
    pub(super) fn new_session(&mut self, cwd: String, ask: u64) {
        let Ok(session) = SessionId::new(uuid::Uuid::new_v4().to_string()) else { return };
        self.st.minted.insert(session.clone(), Minted { cwd: cwd.clone(), hosted: false });
        let branch = (self.inner.stores.branch_of)(std::path::Path::new(&cwd));
        self.emit(Event::SessionCreated { session, cwd, branch, ask });
    }

    /// Enters an unborn session in the catalog under `provider`, which lets a host start for it. A state kept under
    /// another provider (settings chosen before) goes, since what it wants is that provider's.
    fn set_provider(&mut self, session: &SessionId, provider: Provider) {
        let Some(minted) = self.st.minted.get(session).filter(|m| !m.hosted) else {
            return self.refuse(session, "set provider", PROVIDER_FIXED);
        };
        let cwd = minted.cwd.clone();
        if self.st.sessions.get(session).is_some_and(|s| s.provider != provider) {
            self.st.sessions.remove(session);
        }
        self.st.catalog.insert(session.clone(), (provider, Some(cwd)));
    }

    pub(super) fn chat(&mut self, session: &SessionId, window: &str, command: ChatCommand, owner: Option<u64>) {
        if !matches!(command, ChatCommand::Send { .. }) && self.st.sessions.get(session).is_some_and(|s| s.remote.is_some()) {
            return self.forward(session, window, command, owner);
        }
        match command {
            ChatCommand::Send { prompt, text, images, mode } => {
                if let Some(client) = owner {
                    self.st.owners.entry(session.clone()).or_default().insert(prompt.clone(), client);
                }
                self.send(session, window, prompt, text, images, mode)
            }
            ChatCommand::SendNow => self.queue(session, QueueInput::SendNow),
            ChatCommand::Withdraw { prompt } => self.queue(session, QueueInput::Withdraw { prompt }),
            ChatCommand::Stop => self.queue(session, QueueInput::Stop),
            ChatCommand::StopTask { task } => self.stop_task(session, task),
            ChatCommand::Answer { request, answer } => self.answer_card(session, window, request, answer),
            ChatCommand::SetModel { model } => self.set(session, "set model", DriverInput::SetModel { model }),
            ChatCommand::SetEffort { effort } => self.set(session, "set effort", DriverInput::SetEffort { effort }),
            ChatCommand::SetMode { mode } => self.set(session, "set mode", DriverInput::SetMode { mode }),
            ChatCommand::SetProvider { provider } => self.set_provider(session, provider),
            ChatCommand::SetUltracode { on } => self.set(session, "set ultracode", DriverInput::SetUltracode { on }),
            ChatCommand::SetFast { on } => self.set(session, "set fast mode", DriverInput::SetFast { on }),
            ChatCommand::Close { force } => {
                if !force && self.st.sessions.get(session).is_some_and(Session::awaits_user) {
                    self.note(session, ChatEvent::CloseRefused { reason: CLOSE_REFUSED.into() });
                } else {
                    self.close(session, QueueInput::Close);
                }
            }
            ChatCommand::CloseIdle => {
                if self.st.sessions.get(session).is_some_and(Session::rests) {
                    self.close(session, QueueInput::Close);
                }
            }
            ChatCommand::Snapshot => self.snapshot(session),
            ChatCommand::TakeReturned => match self.inner.stores.returned.delivery(session) {
                Ok(returned) if returned.is_empty() => {}
                Ok(entries) => {
                    let (prompts, returned) = entries.into_iter().unzip();
                    self.note(session, ChatEvent::Returned { owner, returned, prompts });
                }
                Err(err) => self.emit(Event::Failed { what: "take returned prompts".into(), error: err.to_string() }),
            },
        }
    }

    /// A prompt from any open window: it spawns the session's host or hands it to the running one, and the window
    /// becomes the host's home.
    fn send(&mut self, session: &SessionId, window: &str, prompt: PromptId, text: String, images: Vec<ImageAttachment>, mode: SendMode) {
        if self.st.quitting {
            return self.refuse_send(session, prompt, ReturnedPrompt { text, images }, "the app is quitting", false);
        }
        let Some(window) = WindowKey::parse(window).and_then(|k| self.st.router.home_for(&k).cloned()) else {
            return self.refuse_send(session, prompt, ReturnedPrompt { text, images }, format!("window {window} is not open"), false);
        };
        if self.st.deleting.contains(session) {
            return self.refuse_send(session, prompt, ReturnedPrompt { text, images }, super::DELETING, true);
        }
        if let Err(why) = self.session(session) {
            return self.refuse_send(session, prompt, ReturnedPrompt { text, images }, why, true);
        }
        if let Some(s) = self.st.sessions.get(session)
            && let Err(why) = self.st.admit(&s.cwd)
        {
            return self.refuse_send(session, prompt, ReturnedPrompt { text, images }, why, true);
        }
        match self.st.registry.claim(session) {
            Claim::Spawn { host, starting } => {
                if let Some(minted) = self.st.minted.get_mut(session) {
                    minted.hosted = true;
                }
                self.emit(Event::Chat(*starting));
                self.st.generations.insert(host, session.clone());
                self.router(RouterInput::HostStarted { session: session.clone(), window });
                let started = self.start(session, host);
                let current = self.current(session);
                self.submit(&current, prompt, text, images, mode);
                if let Err(why) = started {
                    // Nothing ran, so nothing was written: a new session may still go to the other provider.
                    if let Some(minted) = self.st.minted.get_mut(session) {
                        minted.hosted = false;
                    }
                    let exit = HostExit {
                        code: None,
                        stderr_tail: vec![why],
                        closed: false,
                        at_start: true,
                        during_turn: false,
                        spawn_failed: true,
                    };
                    self.observe(session, host, ChatEvent::Exit { exit });
                }
            }
            Claim::Reuse { .. } => {
                self.router(RouterInput::HostTouched { session: session.clone(), window });
                self.submit(session, prompt, text, images, mode);
            }
            Claim::Wait => {
                let back = ReturnedPrompt { text, images };
                self.refuse_send(session, prompt, back, "the session's last host is still closing; send again in a moment", true);
            }
        }
    }

    /// A Send the host will not take: the windows drop its row, and it goes back to the box that sent it (or, with no
    /// window to take it, to disk for the session's next showing).
    pub(super) fn refuse_send(&mut self, session: &SessionId, prompt: PromptId, back: ReturnedPrompt, why: impl Into<String>, open: bool) {
        self.hand_back(session, vec![back], vec![prompt], open);
        self.refuse(session, "send", why);
    }

    /// The session's state, made from what discovery or `SetProvider` said of it on first use.
    fn session(&mut self, session: &SessionId) -> Result<&mut Session, String> {
        if !self.st.sessions.contains_key(session) {
            let Some((provider, cwd)) = self.st.catalog.get(session).cloned() else {
                return Err(if self.st.minted.contains_key(session) {
                    NO_PROVIDER.into()
                } else {
                    format!("no session {session} is known")
                });
            };
            let cwd = cwd.filter(|c| !c.is_empty()).ok_or_else(|| format!("session {session} names no working folder"))?;
            self.st.sessions.insert(session.clone(), Session::new(provider, PathBuf::from(cwd)));
        }
        self.st.sessions.get_mut(session).ok_or_else(|| format!("no session {session} is known"))
    }

    /// Starts generation `host`'s driver; its events come back through `Inner::on_driver`.
    fn start(&mut self, session: &SessionId, host: u64) -> Result<(), String> {
        let s = self.st.sessions.get_mut(session).ok_or_else(|| "the session went away".to_string())?;
        if !s.cwd.is_dir()
            && let Some(cwd) = (self.inner.stores.moved_to)(&s.cwd)?
        {
            s.cwd = cwd;
            s.moved = true;
        }
        if let Some(scratch) = &self.st.launch.confine {
            scratch.check("the working folder", &s.cwd)?;
        }
        let minted = self.st.minted.contains_key(session);
        let mut spec = self.st.launch.spec(s.provider, session, &s.cwd, &s.wants, minted)?;
        spec.moved = s.moved;
        let provider = s.provider;
        spec.returned = self.inner.stores.returned.given_back(session).unwrap_or_else(|err| {
            eprintln!("ccm-core: reading the prompts handed back for {session}: {err}");
            Vec::new()
        });
        spec.env.extend(s.env.iter().cloned());
        if let Some(config) = self.st.launch.shims.clone() {
            self.inner.factory.prepare(provider, &mut spec).map_err(|e| e.to_string())?;
            return self.start_remote(host, config, provider, spec, minted);
        }
        let held = self.st.launch.locks.as_ref().map(|dir| dir.acquire(session.as_str())).transpose().map_err(|e| e.to_string())?;
        self.start_local(host, provider, spec, held)
    }

    pub(super) fn start_local(
        &mut self,
        host: u64,
        provider: Provider,
        spec: crate::driver::DriverSpec,
        held: Option<crate::session_lock::SessionLock>,
    ) -> Result<(), String> {
        let weak = Arc::downgrade(self.inner);
        let sink: Sink = Arc::new(move |event| {
            if let Some(inner) = weak.upgrade() {
                inner.on_driver(host, event);
            }
        });
        let session = spec.session.clone();
        let told = spec.returned.clone();
        let driver = self.inner.factory.start(provider, spec, sink).map_err(|e| e.to_string())?;
        if let Some(s) = self.st.sessions.get_mut(&session) {
            s.driver = Some(Arc::from(driver));
            s.told = told;
            s.held = held;
        }
        Ok(())
    }

    fn submit(&mut self, session: &SessionId, prompt: PromptId, text: String, images: Vec<ImageAttachment>, mode: SendMode) {
        if let Some(client) = self.st.sessions.get(session).and_then(Session::client) {
            client.command(ChatCommand::Send { prompt, text, images, mode }, None);
        } else {
            self.queue(session, QueueInput::Submit { prompt: prompt.clone(), text, images, mode });
            let Some(s) = self.st.sessions.get(session) else { return };
            let held = s.queue.prompts().iter().any(|p| p.id == prompt && p.stage == Stage::Held);
            if let Some(driver) = s.driver.as_ref().filter(|_| held) {
                driver.wake();
            }
        }
    }

    fn queue(&mut self, session: &SessionId, input: QueueInput) {
        let Some(s) = self.st.sessions.get_mut(session) else { return };
        let effects = s.queue.apply(input, now_ms());
        self.queue_effects(session, effects);
    }

    /// An answer the window's card decided: one in flight at a time, and only to a card the host still holds.
    /// An answer refused for a card the host no longer holds (the CLI withdrew it as the answer left, or no host runs)
    /// settles as failed, so the window's lock, which set its flight before the answer left, lets go of it and hands
    /// back what was typed into the card. A second answer to the card already in flight is only refused.
    /// An answer on its way to the CLI makes `window` the host's home; a refused one leaves the home where it was.
    fn answer_card(&mut self, session: &SessionId, window: &str, request: String, answer: RequestAnswer) {
        let (effects, flying) = match self.st.sessions.get_mut(session) {
            Some(s) => {
                let flying = s.lock.in_flight() == Some(request.as_str());
                (s.lock.step(LockInput::Answer { request: request.clone(), answer }).effects, flying)
            }
            None => (vec![LockEffect::Refuse("no host runs for this session".into())], false),
        };
        match effects.as_slice() {
            [LockEffect::Refuse(error)] if !flying => {
                self.note(session, ChatEvent::RequestSettled { request: request.clone(), ok: false, error: Some(error.clone()) });
            }
            _ => self.lock_effects(session, effects),
        }
        // `flying` was another answer's flight; one the driver refused has already settled and let go.
        let sent = !flying && self.st.sessions.get(session).is_some_and(|s| s.lock.in_flight() == Some(request.as_str()));
        if sent && let Some(window) = WindowKey::parse(window) {
            self.router(RouterInput::HostTouched { session: session.clone(), window });
        }
    }

    /// A setting goes to the running CLI and is kept for every later start; with none running it is only kept, and
    /// the windows (and later snapshots) see the settings the next start asks for.
    /// One background task stopped; with no live host there is none to stop.
    fn stop_task(&mut self, session: &SessionId, task: String) {
        match self.try_input(session, DriverInput::StopTask { task }) {
            Ok(()) => {}
            Err(err) => self.refuse(session, STOP_TASK, err.to_string()),
        }
    }

    fn set(&mut self, session: &SessionId, what: &str, input: DriverInput) {
        if let Err(why) = self.session(session) {
            return self.refuse(session, what, why);
        }
        let Some(s) = self.st.sessions.get_mut(session) else { return };
        let models = s.info.as_ref().or_else(|| self.st.infos.get(&s.provider)).map(|i| i.models.as_slice()).unwrap_or_default();
        let wants = s.wants.with(s.provider, models, &input);
        if s.driver.is_none() {
            s.settings = wants.applied(s.provider);
            s.wants = wants;
            let settings = s.settings.clone();
            return self.note(session, ChatEvent::Settings(settings));
        }
        match self.try_input(session, input) {
            Ok(()) | Err(DriverError::Gone) => {
                if let Some(s) = self.st.sessions.get_mut(session) {
                    s.wants = wants;
                }
            }
            Err(err) => self.refuse(session, what, err.to_string()),
        }
    }

    /// The host's state at the seq it covers; with no host, out of band, what the session kept (its waiting prompts,
    /// settings, last failure and exit). A session with no info of its own answers its provider's, whose CLI is asked
    /// what it offers if that lists no models.
    fn snapshot(&mut self, session: &SessionId) {
        let phase = self.st.registry.phase(session);
        let provider = self.st.sessions.get(session).map(|s| s.provider).or_else(|| self.st.catalog.get(session).map(|(p, _)| *p));
        let cached = provider.and_then(|p| self.st.infos.get(&p));
        let snapshot = match self.st.sessions.get(session) {
            Some(s) => s.snapshot(phase, cached),
            None => ChatSnapshot { info: cached.cloned(), ..ChatSnapshot::default() },
        };
        let event = ChatEvent::Snapshot { snapshot: Box::new(snapshot) };
        let host = self.st.registry.slot(session).map(|slot| slot.host);
        match host.and_then(|host| self.st.registry.snapshot(session, host, event.clone())) {
            Some(envelope) => self.emit(Event::Chat(envelope)),
            None => self.note(session, event),
        }
        self.want_info(session);
    }

    /// The app quits: every host closes and hands back what it never read; their drivers are returned to be ended.
    pub(super) fn quit(&mut self) -> Vec<Arc<dyn ChatDriver>> {
        self.st.quitting = true;
        let hosted: Vec<SessionId> = self.st.registry.slots().map(|(id, _)| id.clone()).collect();
        hosted.iter().filter_map(|session| self.end_host(session, QueueInput::Quit)).collect()
    }
}
