//! The worker: takes every command in the order the windows sent them, so a send before a delete reaches the host
//! first, and does the disk and process work `send` must never do on the UI thread. Every answer goes through the
//! outbox.

use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::{ComposerCommand, TitleFailure};
use ccm_domain::lineage::build_tree;
use ccm_domain::{Command, Event, SessionId};
use claude_code_manager_core::image_file;

use crate::driver::{NativeCall, NativeDone};
use crate::persist::open_in_zed;
use crate::store::SessionFile;
use crate::util::{lock, thread};

use super::client::Shared;
use super::media::MediaJob;

#[derive(PartialEq, Eq)]
pub(super) enum Title {
    Armed,
    Asking,
    Done,
}

pub(super) enum Job {
    Command(Box<Command>),
    Detach,
    Ack(SessionId, Vec<ccm_domain::backend::chat::PromptId>),
    Delete(Arc<Shared>, crate::hosts::Reservation, super::engine::Work, Option<super::client::Charge>),
    Client(Arc<Shared>, Box<Command>, Option<super::engine::Work>, Option<super::client::Charge>),
    /// Ends the worker once the commands sent before it are done.
    Stop,
}

/// Runs `jobs` until `Job::Stop`, then says so on `done`.
pub(super) fn run(shared: &Arc<Shared>, jobs: &Receiver<Job>, done: &Sender<()>) {
    for job in jobs {
        match job {
            Job::Command(command) => shared.handle(*command),
            Job::Delete(client, reserved, _work, _charge) => client.delete(reserved),
            Job::Client(client, command, _work, _charge) => client.handle(*command),
            Job::Detach => {
                shared.views.close_all();
                for key in shared.hosts.windows() {
                    shared.hosts.handle(Command::WindowClosed { key: key.clone() });
                    shared.handle(Command::WindowClosed { key });
                }
            }
            Job::Ack(session, prompts) => {
                if let Err(e) = shared.returned.acknowledge(&session, &prompts) {
                    shared.failed("acknowledge returned", e.to_string());
                }
            }
            Job::Stop => break,
        }
    }
    done.send(()).ok();
}

impl Shared {
    pub(super) fn handle(self: &Arc<Self>, command: Command) {
        let window_change = matches!(
            command,
            Command::WindowOpened { .. }
                | Command::WindowShows { .. }
                | Command::WindowReading { .. }
                | Command::WindowClosed { .. }
                | Command::WindowFocused { .. }
                | Command::WindowBlurred { .. }
                | Command::ClaimHosts { .. }
        );
        if window_change {
            let read = lock(&self.windows).apply(&command);
            if let Some((session, at_ms)) = read {
                self.viewed(session, at_ms);
            }
        }
        // `RealBackend::send` gave the router a close already.
        let routed = if matches!(command, Command::WindowClosed { .. }) { None } else { self.hosts.handle(command) };
        if window_change {
            self.watch.wake(super::watch::Wake::Poke);
        }
        let Some(command) = routed else { return };
        // Once the quit began, only what writes the user's own data still runs.
        if self.stopping()
            && !matches!(
                command,
                Command::Meta(_)
                    | Command::Composer(_)
                    | Command::WriteStashBlob { .. }
                    | Command::SaveSettings(_)
                    | Command::SaveSessions(_)
                    | Command::SaveDevice(_)
            )
        {
            return;
        }
        match command {
            Command::LoadSessions => self.refresh(true),
            Command::OpenTranscript { view, session, branch } => self.open_transcript(view, &session, branch.as_deref()),
            Command::CloseTranscript { view } => self.views.close(view),
            Command::GlobalFind { query, page } => self.global_find(&query, page, None),
            Command::FindOnMachine { request_id, query, page, after, before } => {
                self.global_find(&query, page, Some((request_id, after, before)))
            }
            // Each child costs a `.git` probe and a branch read, which a slow disk must not charge to every other command.
            Command::ListDirs { path } => self.off_worker("ccm-dirs", move |shared| {
                let listing = super::dirs::list(&path, shared.programs.home.as_deref()).map_err(|e| format!("{path}: {e}"));
                shared.push([Event::DirListing { path, listing }]);
            }),
            Command::Meta(meta) => match self.meta.apply(meta) {
                Ok(stored) => self.push([Event::Meta { rev: stored.rev, doc: stored.doc }]),
                Err(error) => self.failed("meta", error.to_string()),
            },
            Command::Composer(composer) => self.apply_composer(composer),
            Command::LoadTodos => self.todos_command(None),
            Command::Todo { ask, actor, command } => self.todos_command(Some((ask, actor, command))),
            Command::Projects(projects) => self.projects_command(projects),
            Command::Automations(command) => self.automations_command(command),
            Command::MessagePreviews { session, messages } => self.previews(session, &messages),
            Command::Fork { session, at_message, ask } => self.fork(&session, &at_message, ask),
            Command::RegenerateTitle { session, ask, automatic } => {
                let managed = lock(&self.titles).contains_key(&session);
                if automatic && managed {
                    self.push([Event::TitleRegenerated { session, ask, title: Err(TitleFailure::OptedOut) }]);
                } else {
                    if managed {
                        lock(&self.titles).insert(session.clone(), Title::Done);
                    }
                    self.regenerate_title(session, Some(ask), automatic);
                }
            }
            Command::Delete { sessions } => self.delete(self.hosts.reserve_delete(sessions)),
            Command::Lineage { session } => {
                // Lists a session written a moment ago before the tree is built.
                self.row(&session);
                let nodes = build_tree(&self.rows(), &session);
                self.push([Event::Lineage { session, nodes }]);
            }
            Command::LoadSettings => {
                let config = self.settings.load();
                self.use_settings(config.clone());
                self.push([Event::Settings(config)].into_iter().chain(self.programs.found()));
            }
            cmd @ (Command::SaveSettings(_) | Command::SaveDevice(_) | Command::SaveSessions(_) | Command::PinMachine { .. }) => {
                match self.settings.update(|config| {
                    match cmd {
                        Command::SaveSessions(sessions) => config.sessions = sessions,
                        Command::SaveDevice(mut device) => {
                            // The CLI may change the device roster while a settings window is open.
                            device.machines = std::mem::take(&mut config.device.machines);
                            config.device = device;
                        }
                        Command::PinMachine { target, id } => {
                            if let Some(message) = config.pin_conflict(&target, &id) {
                                return Err(std::io::Error::other(message));
                            }
                            let machine = config
                                .machines
                                .iter_mut()
                                .find(|m| m.ssh_target == target)
                                .ok_or_else(|| std::io::Error::other("unknown machine"))?;
                            if machine.id.as_ref().is_some_and(|old| old != &id) {
                                return Err(std::io::Error::other("machine identity mismatch"));
                            }
                            machine.id = Some(id);
                        }
                        Command::SaveSettings(all) => *config = all,
                        _ => unreachable!(),
                    }
                    Ok(())
                }) {
                    Ok(saved) => {
                        self.use_settings(saved.clone());
                        self.push([Event::Settings(saved)].into_iter().chain(self.programs.found()));
                        self.watch.wake(super::watch::Wake::Poke);
                    }
                    Err(error) => self.failed("save settings", error.to_string()),
                }
            }
            Command::OpenInZed { dir } => {
                if let Err(error) = open_in_zed(&*self.opener, &dir) {
                    self.failed("open in zed", error);
                }
            }
            Command::ReadAttachment { ref path } | Command::ReadImage { ref path } => {
                let local = matches!(command, Command::ReadAttachment { .. });
                let path = path.clone();
                let read = image_file::read_image_at(&path, self.programs.home.as_deref(), image_file::MAX_IMAGE_BYTES);
                let read = read.map(|i| ImageAttachment { media_type: i.media_type, base64: i.data });
                self.push([if local { Event::AttachmentRead { path, read } } else { Event::ImageRead { path, read } }]);
            }
            Command::ReadTurnImage { key } => {
                let read = self.media.read_turn_image(&key, self.programs.home.as_deref(), self.now_ms());
                self.push([Event::TurnImageRead { key, read }]);
            }
            Command::WriteStashBlob { blob, image } => {
                if let Err(error) = self.composer.blobs().write(&blob, &image) {
                    self.failed("stash attachment", error.to_string());
                }
            }
            Command::RefreshUsage { provider } => self.refresh_usage(provider),
            Command::ReadStashBlob { blob } => {
                let read = self.composer.blobs().read(&blob);
                self.push([Event::StashBlobRead { blob, read }]);
            }
            // Only what is read changes, which `Windows` took above.
            Command::WindowBlurred { .. } | Command::WindowReading { .. } => {}
            other => self.failed(&format!("{other:?}"), "the host manager did not take it"),
        }
    }

    fn apply_composer(&self, mut command: ComposerCommand) {
        let keys = lock(&self.composer_keys);
        let resolve = |key: &mut String| {
            if let Some(current) = keys.get(key) {
                key.clone_from(current);
            }
        };
        match &mut command {
            ComposerCommand::SetDraft { key, .. }
            | ComposerCommand::SetPick { key, .. }
            | ComposerCommand::PushStash { key, .. }
            | ComposerCommand::RemoveStash { key, .. }
            | ComposerCommand::ClearStashes { key }
            | ComposerCommand::SetCreation { key, .. } => resolve(key),
            ComposerCommand::MoveDraft { from, to } => {
                resolve(from);
                resolve(to);
            }
            ComposerCommand::Load => {}
        }
        match self.composer.apply(command, self.now_ms()) {
            Ok(stored) => self.push([Event::Composer { rev: stored.rev, doc: stored.doc }]),
            Err(error) => self.failed("composer", error.to_string()),
        }
    }

    /// Previews of `messages` in `session`'s file, which is listed again first when it was written a moment ago.
    fn previews(&self, session: SessionId, messages: &[String]) {
        let Some(row) = self.row(&session) else { return self.failed("message previews", format!("no session {session} is listed")) };
        let previews = self.store.previews(&SessionFile::from(&row), messages);
        self.push([Event::MessagePreviews { session, previews }]);
    }

    pub(super) fn regenerate_title(self: &Arc<Self>, session: SessionId, ask: Option<u64>, automatic: bool) {
        let Some(row) = self.row(&session) else {
            let why = format!("no session {session} is listed");
            return self.title_result(session, ask, Err(TitleFailure::Failed(why)));
        };
        let pending = self.work();
        let shared = self.clone();
        let slicer = self.store.title_slicer();
        let meta = self.meta.clone();
        let started = thread("ccm-title-slice", move || {
            let id = row.id.clone();
            let hosts = shared.hosts.clone();
            let done = move |title| {
                let _pending = pending;
                shared.title_result(id, ask, title);
            };
            if automatic && (hosts.titles_opted_out(&row.id) || (ask.is_none() && crate::persist::aliased(meta.path(), [row.id.as_str()])))
            {
                return done(Err(TitleFailure::OptedOut));
            }
            match slicer.slice(&SessionFile::from(&row), row.lineage.fork_boundary.as_deref()) {
                Ok(Some(description)) => hosts.regenerate_title(&row.id, description, Box::new(done)),
                Ok(None) => done(Err(TitleFailure::TooShort)),
                Err(why) => done(Err(TitleFailure::Failed(why))),
            }
        });
        if let Err(e) = started {
            self.title_result(session, ask, Err(TitleFailure::Failed(e.to_string())));
        }
    }

    fn title_result(&self, session: SessionId, ask: Option<u64>, title: Result<String, TitleFailure>) {
        if let Some(ask) = ask {
            return self.push([Event::TitleRegenerated { session, ask, title }]);
        }
        let mut titles = lock(&self.titles);
        if titles.get(&session) != Some(&Title::Asking) {
            return;
        }
        let next = if matches!(title, Err(TitleFailure::TooShort)) { Title::Armed } else { Title::Done };
        titles.insert(session.clone(), next);
        drop(titles);
        if let Ok(title) = title {
            match self.meta.automatic_title(session, title) {
                Ok(stored) => self.broadcast.push([Event::Meta { rev: stored.rev, doc: stored.doc }]),
                Err(e) => self.failed("automatic title", e.to_string()),
            }
        }
    }

    /// Copies `session` up to `at_message`, or has its CLI fork it there (`Provider::forks_natively`, where
    /// `at_message` names the last turn kept, on a thread of its own); the list is sent again first, so the window can
    /// open the fork at once.
    fn fork(self: &Arc<Self>, session: &SessionId, at_message: &str, ask: u64) {
        let Some(row) = self.row(session) else { return self.forked(session, ask, Err(format!("no session {session} is listed"))) };
        if row.provider.forks_natively() {
            let call = NativeCall::Fork { session: session.clone(), point: at_message.to_owned() };
            let session = session.clone();
            return self.off_worker("ccm-native-fork", move |shared| {
                let made = match shared.hosts.native(row.provider, call) {
                    Ok(NativeDone::Forked(made)) => Ok(made),
                    Ok(NativeDone::Archived) => Err("the CLI archived instead of forking".to_owned()),
                    Err(error) => Err(error),
                };
                shared.forked(&session, ask, made);
            });
        }
        let made = self.store.fork(&SessionFile::from(&row), at_message).map(|forked| {
            for repair in forked.repairs {
                eprintln!("ccm-core: fork of {session}: {repair}");
            }
            forked.session
        });
        self.forked(session, ask, made);
    }

    /// Answers a fork of `session`, listing a fork that was made first.
    fn forked(&self, session: &SessionId, ask: u64, made: Result<SessionId, String>) {
        if let Ok(id) = &made {
            lock(&self.titles).insert(id.clone(), Title::Armed);
            self.refresh(false);
            self.media_jobs.send(MediaJob::CopyFork { from: session.clone(), to: id.clone() }).ok();
        }
        self.push([Event::Forked { from: session.clone(), ask, made }]);
    }

    /// Runs `work` on a thread named `name`, so a CLI's one-shot run never holds up the commands behind it; when no
    /// thread starts, it runs here.
    pub(super) fn off_worker(self: &Arc<Self>, name: &str, work: impl FnOnce(&Shared) + Send + 'static) {
        let pending = self.work();
        let slot = Arc::new(Mutex::new(Some((work, pending))));
        let (taken, shared) = (Arc::clone(&slot), Arc::clone(self));
        let started = thread(name, move || {
            let work = lock(&taken).take();
            if let Some((work, _pending)) = work {
                work(&shared);
            }
        });
        let unstarted = if started.is_err() { lock(&slot).take() } else { None };
        if let Some((work, _pending)) = unstarted {
            work(self);
        }
    }
}
