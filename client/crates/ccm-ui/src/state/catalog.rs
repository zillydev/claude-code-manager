//! Everything the backend reported that is addressed to no one window, as every window reads it: one `Data` behind
//! the shared lock, each part with its own version, so a window copies it (cheap `Arc` clones) only when a part it
//! has not seen changed. Bookmark previews are asked for from here too, so windows never ask twice.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;

use ccm_core::Command;
use ccm_core::persist::edited;
use ccm_domain::archive::{self, archived};
use ccm_domain::backend::automations::{AutomationOutcome, AutomationsDoc};
use ccm_domain::backend::chat::{ChatEvent, ChatInfo};
use ccm_domain::backend::meta::SessionMeta;
use ccm_domain::backend::projects::Place;
use ccm_domain::backend::{ComposerDoc, Config, MessagePreview, MetaCommand, MetaDoc, ProjectActionOutcome, ProjectsDoc, SessionActivity};
use ccm_domain::lineage::LineageNode;
use ccm_domain::usage::UsageBoard;
use ccm_domain::{DirListing, Event, MachineId, Provider, SessionId, SessionRow, SessionState};

use super::ZED_FAILURE;
use super::names::display_name;
use super::shared::FirstSend;
use crate::list::unread::{self, Viewed};
pub use automations::Runs;
pub use chat::{Handed, SessionChat};
pub use machines::{Docs, GRACE_MS, Link, Machine, QUIET_MS, THIS_MAC};
pub use pictures::{Again, Picture, TurnPicture};
pub use retitle::Retitle;
use stash::Move;
pub use stash::blob_gone;
pub(in crate::state) use stash::stored;

/// Each part's count of changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Versions {
    pub sessions: u64,
    pub todos: u64,
    pub projects: u64,
    pub activity: u64,
    pub warnings: u64,
    pub tools: u64,
    pub meta: u64,
    pub settings: u64,
    pub programs: u64,
    pub previews: u64,
    pub pictures: u64,
    pub lineage: u64,
    /// Deletes, new sessions, forks and rekeys.
    pub outcomes: u64,
    pub chat: u64,
    /// A fold's host facts a row's model label reads (`SessionChat::host_facts`), which every window draws.
    pub hosts: u64,
    pub infos: u64,
    pub composer: u64,
    pub failure: u64,
    pub viewed: u64,
    pub titles: u64,
    pub machines: u64,
    pub listings: u64,
    pub usage: u64,
    /// The automations and the runs loaded of them.
    pub automations: u64,
}

/// `Event::Failed`'s `what` for message previews.
const PREVIEWS_FAILURE: &str = "message previews";
/// `Event::Failed`'s `what` for a settings save.
pub const SETTINGS_FAILURE: &str = "save settings";
/// `Event::Failed`'s `what` for a meta write.
pub const META_FAILURE: &str = "meta";
/// `Event::Failed`'s `what` for a drafts or picks write.
const COMPOSER_FAILURE: &str = "composer";
/// A connection's own failures, which its machine's status shows rather than the failure banner.
const CONNECTION_FAILURES: [&str; 3] = ["daemon", "reattach", "machine"];
/// The failure an `Event::TranscriptFailed` shows.
const OPEN_FAILURE: &str = "open transcript";
/// How many fork answers the catalog keeps for their windows to find: more than ever wait at once.
const FORKS_KEPT: usize = 16;
/// How many answers to project actions the catalog keeps for their windows: a first clone's can take a minute.
const ANSWERS_KEPT: usize = 64;
/// How many delete answers the catalog keeps for its windows to read: more than ever arrive between two frames.
const DELETES_KEPT: usize = 16;

/// A bookmarked message's preview: asked for, in, not in its session's file, or the ask failed (asked again when the
/// list or the meta changes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Preview {
    Asked,
    Ready(MessagePreview),
    Missing,
    Failed,
}

/// A command that failed: `what` names it (`open in zed`, `fork`) and `error` says why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub what: String,
    pub error: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.what, self.error)
    }
}

/// What an open in Zed has come to.
pub(super) enum ZedAnswer {
    /// Nothing yet, which is all an open that works ever says.
    Waiting,
    /// Something was opened since, in any window: a failure is that one's.
    Superseded,
    Failed(Failure),
}

/// A session `NewSession` minted: the ask it answered, the CLI its first send chose (the start screen's tab, named to
/// core with `SetProvider`), its folder and the branch checked out there, and whether a prompt went to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Created {
    pub ask: u64,
    pub machine: MachineId,
    pub provider: Option<Provider>,
    pub cwd: String,
    pub branch: Option<String>,
    pub sent: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Deleted {
    pub sessions: Vec<SessionId>,
    pub refused: Vec<(SessionId, String)>,
    pub warnings: Vec<String>,
}

/// Where a folder stands in the registry, a workspace by its index there.
#[derive(Clone, Copy, Debug)]
enum At {
    Workspace(usize),
    Stray,
    Hidden,
}

#[derive(Clone, Debug, Default)]
pub struct Data {
    /// Most recently changed first.
    pub rows: Arc<Vec<SessionRow>>,
    pub activity: Arc<Vec<SessionActivity>>,
    /// This Mac's project registry, empty until its backend says (`versions.projects` counts from then).
    pub projects: Arc<ProjectsDoc>,
    pub todos: Arc<ccm_domain::backend::TodosDoc>,
    /// `projects` without the automations' workspaces, and with those alone.
    pub work: Arc<ProjectsDoc>,
    pub automated: Arc<ProjectsDoc>,
    /// This Mac's automations, empty until its backend says.
    pub automations: Arc<AutomationsDoc>,
    runs: Arc<BTreeMap<String, Runs>>,
    /// The latest answers to this app's automation actions, by ask.
    pub(super) automation_answers: Arc<BTreeMap<u64, AutomationOutcome>>,
    /// Where each folder This Mac's rows ran in stands in the registry.
    places: Arc<HashMap<String, At>>,
    /// The registry's latest answers to this app's project actions, by ask.
    pub answers: Arc<BTreeMap<u64, ProjectActionOutcome>>,
    /// The first prompts pressed for workspaces not made yet, by their start screen's draft key.
    pub first_sends: Arc<BTreeMap<String, FirstSend>>,
    pub warnings: Arc<Vec<String>>,
    /// Every tool the sessions called, most used first.
    pub tools: Arc<Vec<(String, u64)>>,
    /// Every machine's meta merged (`machines`), with this app's writes not yet answered already applied.
    pub meta: Arc<MetaDoc>,
    /// `None` until the first `Settings`: nothing may save settings before then, or it would overwrite the file.
    pub settings: Option<Arc<Config>>,
    /// Saves sent and not yet answered; `settings` already holds the newest, so only the last answer replaces it.
    settings_pending: usize,
    /// The program new sessions of a provider whose binary Settings names run under This Mac's stored settings, or
    /// why none would; absent until the backend says.
    pub programs: BTreeMap<Provider, Result<String, String>>,
    /// Each machine's own documents, which `rows`, `activity`, `meta` and `composer` merge.
    docs: BTreeMap<MachineId, Docs>,
    /// The configured machines' connections, This Mac's included once its daemon says.
    pub machines: Arc<Vec<Machine>>,
    /// Which machine lists each session.
    owners: Arc<BTreeMap<SessionId, MachineId>>,
    /// Sessions a machine minted (new, forked, rekeyed) before any list holds them.
    born: BTreeMap<SessionId, MachineId>,
    /// This Mac's home folder.
    pub local_home: Option<String>,
    /// Remote folder listings by machine and the path asked.
    pub listings: Arc<BTreeMap<(MachineId, String), Result<DirListing, String>>>,
    /// This Mac's providers' account limits.
    pub usage: Arc<UsageBoard>,
    /// Document writes to send, each to its machine.
    writes: Vec<(MachineId, Command)>,
    /// Per session, per message uuid: only bookmarked messages'.
    pub previews: Arc<BTreeMap<SessionId, BTreeMap<String, Preview>>>,
    /// The image files composer drafts or legacy daemons name, by path.
    pub pictures: Arc<BTreeMap<Option<ccm_domain::MachineId>, BTreeMap<String, Picture>>>,
    /// Per-turn archived/live transcript images, bounded to recent sessions (`turn_picture_sessions`).
    pub turn_pictures: Arc<BTreeMap<MachineId, BTreeMap<ccm_domain::backend::TurnImageKey, TurnPicture>>>,
    /// Recent `(machine, session)` order for bounding `turn_pictures` memory.
    turn_picture_sessions: VecDeque<(MachineId, SessionId)>,
    /// The image blobs of drafts and stashed prompts, by machine and blob filename.
    pub stash_blobs: Arc<BTreeMap<ccm_domain::MachineId, BTreeMap<String, Picture>>>,
    /// Drafts and stashes on their way to another machine, still waiting on their images' reads.
    moves: Vec<Move>,
    pub lineage: Arc<BTreeMap<SessionId, Vec<LineageNode>>>,
    /// The last `DELETES_KEPT` delete answers, numbered from 1 in the order they came, so a window reads every one
    /// that came since it last looked even when several fold between two of its frames.
    pub deleted: Arc<VecDeque<(u64, Arc<Deleted>)>>,
    /// Every new session no list holds yet, by id (its new one once the CLI renames it), until a list holds it, it is
    /// deleted, or the window that showed it leaves it before any prompt went to it.
    pub created: Arc<BTreeMap<SessionId, Created>>,
    /// What each provider's CLI on This Mac last said it offers (`Event::ProviderInfo`); `info_on` reads a remote's.
    pub infos: Arc<BTreeMap<Provider, ChatInfo>>,
    /// This app's `NewSession` asks not yet answered, each with the machine it went to.
    asked: BTreeMap<u64, MachineId>,
    /// The latest forks' answers by ask: the session each made, or why it failed.
    pub forked: Arc<BTreeMap<u64, Result<SessionId, String>>>,
    /// Sessions the CLI renamed, old id to new.
    pub rekeyed: Arc<BTreeMap<SessionId, SessionId>>,
    /// Every session's host events, folded once (`chat::SessionChat`) past each machine's floors that drop stale ones.
    pub chat: Arc<BTreeMap<SessionId, Arc<SessionChat>>>,
    /// Every machine's drafts and picks merged, with this app's writes not yet answered already applied.
    pub composer: Arc<ComposerDoc>,
    /// The backend's clock as the last drain read it, which folded events are stamped with.
    pub(super) now_ms: i64,
    /// The last command that failed, Open in Zed's and an archive's aside; a fresh session list clears it.
    pub failure: Option<Failure>,
    /// Why the last Open in Zed failed, until dismissed or the next one.
    pub zed_failure: Option<Failure>,
    /// Why a machine last refused an archive, until dismissed: a list follows a reconnect at once, and would clear it.
    pub archive_failure: Option<Failure>,
    /// How many times any window opened something in Zed: the last one's ticket.
    zed_opens: u64,
    /// What every window has shown of each session (`list::unread`), seeded by the first list.
    pub viewed: Arc<Viewed>,
    /// The call of the last card the user read in each session, whose live reply may carry no time to hold to `viewed`.
    pub(super) seen_calls: Arc<BTreeMap<SessionId, String>>,
    /// Last home window key reported for each session, so update restarts preserve cold unread Space badges.
    pub last_home: BTreeMap<SessionId, String>,
    /// Each session's regenerated title while out or failed (`retitle`).
    pub titles: Arc<BTreeMap<SessionId, Retitle>>,
    /// Titles answered and not yet stored as aliases, which the shared state sends once the fold is done.
    named: Vec<(SessionId, String)>,
    pub versions: Versions,
}

impl Data {
    /// Places every folder This Mac's rows ran in that is not placed yet; a new registry places them all afresh.
    fn place_rows(&mut self) {
        let unplaced = |r: &&SessionRow| r.machine == MachineId::Local && r.cwd.as_ref().is_some_and(|c| !self.places.contains_key(c));
        let folders: BTreeSet<&String> = self.rows.iter().filter(unplaced).filter_map(|r| r.cwd.as_ref()).collect();
        if folders.is_empty() {
            return;
        }
        let projects = &self.projects;
        let at = |cwd: &str| match projects.place(cwd) {
            Place::Workspace(p) => projects.workspaces.iter().position(|w| w.id == p.id).map_or(At::Stray, At::Workspace),
            Place::Stray => At::Stray,
            Place::Hidden => At::Hidden,
        };
        let placed: Vec<(String, At)> = folders.into_iter().map(|cwd| (cwd.clone(), at(cwd))).collect();
        Arc::make_mut(&mut self.places).extend(placed);
    }

    /// Where `row`'s folder stands in the registry, which describes This Mac alone.
    pub fn place_of(&self, row: &SessionRow) -> Place<'_> {
        match row.cwd.as_ref().filter(|_| row.machine == MachineId::Local).map(|cwd| self.places.get(cwd)) {
            Some(Some(At::Workspace(at))) => self.projects.workspaces.get(*at).map_or(Place::Stray, Place::Workspace),
            Some(Some(At::Hidden)) => Place::Hidden,
            Some(Some(At::Stray)) | None => Place::Stray,
            Some(None) => self.projects.place_of(row),
        }
    }

    /// Folds `event` in, or hands it back when it is addressed to a window (a link's target, a transcript view's).
    pub(super) fn absorb(&mut self, event: Event) -> Option<Event> {
        match event {
            Event::MachineEvent { machine, payload, .. } => self.absorb_on(&machine, payload.0),
            Event::Machine(snapshot) => {
                let up = matches!(snapshot.status, ccm_domain::MachineStatus::Connected { .. });
                let id = snapshot.id.clone();
                let was = id.as_ref().is_some_and(|id| self.connected(id));
                self.machine_changed(snapshot);
                self.follow_capabilities();
                if let Some(id) = id.filter(|_| was != up) {
                    self.forget_listings(&id);
                    self.settle_asks(&id);
                    // The connection's authoritative documents follow; held writes go out on top of each.
                    if up {
                        let docs = self.docs_mut(&id);
                        (docs.resync_meta, docs.resync_composer) = (true, true);
                    } else {
                        self.return_held(&id);
                    }
                }
                None
            }
            event => self.absorb_on(&MachineId::Local, event),
        }
    }

    /// `absorb` for an event `machine`'s daemon sent.
    fn absorb_on(&mut self, machine: &MachineId, event: Event) -> Option<Event> {
        let v = &mut self.versions;
        match event {
            Event::Reattached { epoch_changed } => {
                let docs = self.docs_mut(machine);
                docs.meta_pending = 0;
                docs.composer_pending = 0;
                // Drafts the dead connection never answered go again, ahead of what waited offline. A meta write is not
                // replayed: a bookmark toggle sent twice would undo itself.
                let lost = std::mem::take(&mut docs.inflight);
                docs.outbox.splice(0..0, lost);
                // This Mac never reads as disconnected, so no status flip asks for its held writes; the reattach does.
                if *machine == MachineId::Local {
                    docs.resync_composer = true;
                }
                if epoch_changed {
                    docs.floors = ccm_domain::machines::host::Floors::new();
                    docs.meta_rev = None;
                }
                docs.activity = Arc::default();
                if *machine == MachineId::Local {
                    self.settings_pending = 0;
                    Arc::make_mut(&mut self.usage).reconnected();
                    self.versions.usage += 1;
                }
                self.unsettle_answers(machine);
                self.settle_asks(machine);
                self.merge_activity();
                self.versions.activity += 1;
            }
            Event::Sessions(rows) => {
                if !self.docs.get(machine).is_some_and(|d| d.listed) {
                    let mut seeded = unread::seed(&rows);
                    seeded.extend(Arc::unwrap_or_clone(std::mem::take(&mut self.viewed)));
                    self.viewed = Arc::new(seeded);
                    self.versions.viewed += 1;
                }
                self.forget_missing_previews(&rows);
                self.forget_created(|id| rows.iter().any(|r| r.id == *id));
                for row in &rows {
                    self.born.remove(&row.id);
                }
                let docs = self.docs_mut(machine);
                docs.rows = Arc::new(rows);
                docs.listed = true;
                self.merge_lists();
                self.merge_docs();
                self.place_rows();
                let v = &mut self.versions;
                v.sessions += 1;
                if self.failure.take().is_some() {
                    v.failure += 1;
                }
            }
            Event::Activity(activity) => {
                for a in &activity {
                    if let Some(window) = &a.window {
                        self.last_home.insert(a.session.clone(), window.clone());
                    }
                }
                self.docs_mut(machine).activity = Arc::new(activity);
                self.merge_activity();
                self.versions.activity += 1;
            }
            Event::Warnings(warnings) => {
                self.docs_mut(machine).warnings = Arc::new(warnings);
                self.merge_lists();
                self.versions.warnings += 1;
            }
            Event::Tools { tools } => {
                self.docs_mut(machine).tools = Arc::new(tools);
                self.merge_lists();
                self.versions.tools += 1;
            }
            Event::Program { provider, found } => {
                self.docs_mut(machine).programs.insert(provider, found);
                self.merge_lists();
                self.versions.programs += 1;
            }
            Event::ProviderInfo { info } => self.stand_in(machine, &info),
            Event::Meta { rev, doc } => {
                let docs = self.docs_mut(machine);
                docs.meta_pending = docs.meta_pending.saturating_sub(1);
                if docs.meta_pending == 0 && docs.meta_rev.is_none_or(|seen| rev >= seen) {
                    let doc = docs.outbox.iter().fold(doc, |doc, w| match w {
                        Command::Meta(command) => edited(&doc, command.clone()),
                        _ => doc,
                    });
                    docs.meta = Arc::new(doc);
                    docs.meta_rev = Some(rev);
                    if std::mem::take(&mut docs.resync_meta) {
                        self.flush_outbox(machine, |c| matches!(c, Command::Meta(_)));
                    }
                    self.merge_docs();
                    self.versions.meta += 1;
                    self.drop_unmarked_previews();
                }
            }
            Event::Settings(config) => {
                if *machine == MachineId::Local {
                    self.settings_pending = self.settings_pending.saturating_sub(1);
                    if self.settings_pending == 0 {
                        self.settings = Some(Arc::new(config));
                        v.settings += 1;
                    }
                }
            }
            Event::MessagePreviews { session, previews } => {
                let known = Arc::make_mut(&mut self.previews).entry(session).or_default();
                known.extend(previews.into_iter().map(|p| (p.message_uuid.clone(), Preview::Ready(p))));
                // One ask per session is in flight, so what it asked and did not get is not in the file.
                known.values_mut().filter(|p| **p == Preview::Asked).for_each(|p| *p = Preview::Missing);
                v.previews += 1;
            }
            Event::ImageRead { path, read } => self.picture(Some(machine.clone()), path, read),
            Event::TurnImageRead { key, read } => self.turn_picture(machine.clone(), key, read),
            Event::AttachmentRead { path, read } => self.picture(None, path, read),
            Event::StashBlobRead { blob, read } => self.stash_blob_read(machine.clone(), blob, read),
            Event::DirListing { path, listing } => {
                Arc::make_mut(&mut self.listings).insert((machine.clone(), path), listing);
                v.listings += 1;
            }
            Event::Machine(_) | Event::MachineEvent { .. } | Event::MachineFind { .. } => {}
            // A remote's CLIs bill another account: the popover is this Mac's.
            Event::Usage { provider, update } if *machine == MachineId::Local => {
                Arc::make_mut(&mut self.usage).apply(provider, update);
                v.usage += 1;
            }
            Event::Usage { .. } => {}
            // A remote's registry names folders this Mac does not have.
            Event::Todos(doc) => {
                if *machine == MachineId::Local && (v.todos == 0 || *self.todos != doc) {
                    self.todos = Arc::new(doc);
                    v.todos += 1;
                }
            }
            Event::TodoResult { .. } if *machine != MachineId::Local => {}
            Event::TodoResult { .. } => return Some(event),
            Event::Projects(doc) if *machine == MachineId::Local => {
                self.projects = Arc::new(doc);
                v.projects += 1;
                self.part_projects();
                self.places = Arc::default();
                self.place_rows();
            }
            Event::Projects(_) => {}
            Event::Automations(doc) if *machine == MachineId::Local => self.automations_read(doc),
            Event::AutomationAction { ask, outcome } if *machine == MachineId::Local => self.automation_answered(ask, outcome),
            Event::AutomationRuns(page) if *machine == MachineId::Local => self.runs_read(page),
            Event::Automations(_) | Event::AutomationAction { .. } | Event::AutomationRuns(_) => {}
            // Only this Mac's registry is asked (`ask_project`), and its answer names the folder a session starts in.
            Event::ProjectAction { ask, outcome } if *machine == MachineId::Local => {
                let answers = Arc::make_mut(&mut self.answers);
                answers.insert(ask, outcome);
                while answers.len() > ANSWERS_KEPT {
                    answers.pop_first();
                }
                v.outcomes += 1;
            }
            Event::ProjectAction { .. } => {}
            Event::Lineage { session, nodes } => {
                Arc::make_mut(&mut self.lineage).insert(session, nodes);
                v.lineage += 1;
            }
            Event::TitleRegenerated { session, ask, title } => self.retitled(session, ask, title),
            Event::Deleted { sessions, refused, warnings } => {
                self.forget_created(|id| sessions.contains(id));
                self.forget_titles(&sessions);
                self.forget_turn_pictures(machine, &sessions);
                for id in &sessions {
                    self.last_home.remove(id);
                }
                if sessions.iter().any(|id| self.seen_calls.contains_key(id)) {
                    Arc::make_mut(&mut self.seen_calls).retain(|id, _| !sessions.contains(id));
                }
                let deleted = Arc::make_mut(&mut self.deleted);
                let number = deleted.back().map_or(1, |(n, _)| n + 1);
                deleted.push_back((number, Arc::new(Deleted { sessions, refused, warnings })));
                if deleted.len() > DELETES_KEPT {
                    deleted.pop_front();
                }
                self.versions.outcomes += 1;
            }
            Event::SessionCreated { session, cwd, branch, ask } => {
                // Another machine's answer leaves the ask to the one it went to.
                if self.asked.get(&ask) == Some(machine) {
                    self.asked.remove(&ask);
                    self.born.insert(session.clone(), machine.clone());
                    let made = Created { ask, machine: machine.clone(), provider: None, cwd, branch, sent: false };
                    Arc::make_mut(&mut self.created).insert(session, made);
                    v.outcomes += 1;
                }
            }
            Event::Forked { ask, made, .. } => {
                if let Ok(id) = &made {
                    self.born.insert(id.clone(), machine.clone());
                }
                let forked = Arc::make_mut(&mut self.forked);
                forked.insert(ask, made);
                while forked.len() > FORKS_KEPT {
                    forked.pop_first();
                }
                self.versions.outcomes += 1;
            }
            Event::SessionRekeyed { from, to } => {
                self.born.insert(to.clone(), machine.clone());
                self.rekey_chat(machine, &from, &to);
                self.rekey_title(&from, &to);
                self.rekey_turn_pictures(machine, &from, &to);
                if self.created.contains_key(&from) {
                    let created = Arc::make_mut(&mut self.created);
                    if let Some(made) = created.remove(&from) {
                        created.insert(to.clone(), made);
                    }
                }
                if self.viewed.contains_key(&from) {
                    let viewed = Arc::make_mut(&mut self.viewed);
                    if let Some(seen) = viewed.remove(&from) {
                        viewed.insert(to.clone(), seen);
                    }
                    self.versions.viewed += 1;
                }
                if self.seen_calls.contains_key(&from) {
                    let seen = Arc::make_mut(&mut self.seen_calls);
                    if let Some(call) = seen.remove(&from) {
                        seen.insert(to.clone(), call);
                    }
                }
                if let Some(window) = self.last_home.remove(&from) {
                    self.last_home.insert(to.clone(), window);
                }
                Arc::make_mut(&mut self.rekeyed).insert(from, to);
                self.versions.outcomes += 1;
            }
            Event::Chat(envelope) => {
                if !self.elsewhere(machine, &envelope.session) && self.docs_mut(machine).floors.admit(&envelope) {
                    let settings = if let ChatEvent::Settings(applied) = &envelope.event { Some(applied.clone()) } else { None };
                    let unspawned = matches!(&envelope.event, ChatEvent::Exit { exit } if exit.spawn_failed);
                    let session = Arc::make_mut(Arc::make_mut(&mut self.chat).entry(envelope.session.clone()).or_default());
                    let before = SessionChat::moves_host_facts(&envelope.event).then(|| session.host_facts());
                    session.apply(envelope.event, self.now_ms);
                    let v = &mut self.versions;
                    v.chat += 1;
                    if before.is_some_and(|b| b != session.host_facts()) {
                        v.hosts += 1;
                    }
                    if let Some(applied) = settings {
                        self.follow_settings(&envelope.session, &applied);
                    }
                    if unspawned {
                        self.unsend(&envelope.session);
                    }
                }
            }
            Event::Composer { doc, .. } => {
                let now = self.now_ms;
                let docs = self.docs_mut(machine);
                docs.composer_pending = docs.composer_pending.saturating_sub(1);
                docs.composer_answered();
                if docs.composer_pending == 0 {
                    let doc = docs.outbox.iter().fold(doc, |doc, w| match w {
                        Command::Composer(command) => doc.edited(command.clone(), now),
                        _ => doc,
                    });
                    let resync = std::mem::take(&mut docs.resync_composer);
                    let unstored = self.take_composer(machine, doc);
                    if resync {
                        self.flush_outbox(machine, |c| matches!(c, Command::Composer(_) | Command::WriteStashBlob { .. }));
                    }
                    self.merge_docs();
                    self.store_images(machine, unstored);
                    self.versions.composer += 1;
                }
            }
            Event::Failed { what, error } => {
                if what == PREVIEWS_FAILURE {
                    let asked = Arc::make_mut(&mut self.previews).values_mut().flat_map(BTreeMap::values_mut);
                    asked.filter(|p| **p == Preview::Asked).for_each(|p| *p = Preview::Failed);
                    v.previews += 1;
                }
                if what == SETTINGS_FAILURE {
                    self.settings_pending = self.settings_pending.saturating_sub(1);
                }
                let docs = self.docs_mut(machine);
                if what == META_FAILURE {
                    docs.meta_pending = docs.meta_pending.saturating_sub(1);
                }
                if what == COMPOSER_FAILURE {
                    docs.composer_pending = docs.composer_pending.saturating_sub(1);
                    docs.composer_answered();
                }
                if what == archive::FAILURE {
                    self.archive_failure = Some(Failure { what, error });
                    self.versions.failure += 1;
                } else if what == ZED_FAILURE {
                    self.zed_failure = Some(Failure { what, error });
                    self.versions.failure += 1;
                } else if !CONNECTION_FAILURES.contains(&what.as_str()) {
                    self.failure = Some(Failure { what, error });
                    self.versions.failure += 1;
                }
            }
            Event::TranscriptFailed { view, error } => {
                self.failure = Some(Failure { what: OPEN_FAILURE.into(), error: error.clone() });
                v.failure += 1;
                return Some(Event::TranscriptFailed { view, error });
            }
            addressed @ (Event::OpenSession { .. }
            | Event::FindResults(_)
            | Event::FindRefused { .. }
            | Event::LinkRefused { .. }
            | Event::Transcript { .. }
            | Event::TranscriptDelta { .. }
            | Event::AutomationLog(_)) => {
                return Some(addressed);
            }
        }
        None
    }

    /// A save of `next` was sent: every window shows it at once, and an edit made before the answer builds on it.
    pub(super) fn saving(&mut self, next: Config) {
        self.settings = Some(Arc::new(next));
        self.settings_pending += 1;
        self.versions.settings += 1;
    }

    /// A meta load or write is going out: every window shows its edit at once, and an edit made before the answer
    /// builds on it. A remote machine registers a tag it lacks in the colour every window already shows it in.
    pub(super) fn sending_meta(&mut self, command: MetaCommand) {
        // An alias written by any other hand than the title's own answer ends a title still out for it.
        if let MetaCommand::SetAlias { session, .. } = &command {
            self.end_title(session, false);
        }
        let machine = self.meta_machine(&command);
        let docs = self.docs_mut(&machine);
        let command = match command {
            MetaCommand::SetTags { session, tags } => {
                let own = Arc::clone(&docs.meta);
                let missing = machines::unregistered(&own, &self.meta, &tags);
                if missing.is_empty() {
                    MetaCommand::SetTags { session, tags }
                } else {
                    let mut next = MetaDoc::clone(&own);
                    next.tags.extend(missing);
                    next.sessions.entry(session.to_string()).or_default().tags = tags;
                    MetaCommand::Save { base: MetaDoc::clone(&own), next }
                }
            }
            command => command,
        };
        let docs = self.docs_mut(&machine);
        if command != MetaCommand::Load {
            docs.meta = Arc::new(edited(&docs.meta, command.clone()));
            self.merge_docs();
            self.versions.meta += 1;
            self.drop_unmarked_previews();
        }
        self.write(machine, Command::Meta(command));
    }

    /// The machine a meta command writes to: its session's, This Mac's for a load.
    fn meta_machine(&self, command: &MetaCommand) -> MachineId {
        match command {
            MetaCommand::Load => MachineId::Local,
            MetaCommand::SetAlias { session, .. }
            | MetaCommand::SetNote { session, .. }
            | MetaCommand::SetTags { session, .. }
            | MetaCommand::ToggleBookmark { session, .. }
            | MetaCommand::SetPromoted { session, .. }
            | MetaCommand::SetMode { session, .. }
            | MetaCommand::CloseAsk { session, .. }
            | MetaCommand::Rekey { to: session, .. } => self.machine_of(session),
            // One machine's sessions, as `archive_sessions` batches them.
            MetaCommand::SetArchived { sessions, .. } => sessions.first().map_or(MachineId::Local, |id| self.machine_of(id)),
            MetaCommand::Save { base, next } => {
                let moved = next.sessions.iter().find(|(id, m)| base.sessions.get(*id) != Some(*m)).map(|(id, _)| id);
                moved.and_then(|id| SessionId::new(id.clone()).ok()).map_or(MachineId::Local, |id| self.machine_of(&id))
            }
        }
    }

    /// Sends a document write to `machine` now, or holds it there until it reconnects.
    pub(super) fn write(&mut self, machine: MachineId, command: Command) {
        let up = self.connected(&machine);
        let docs = self.docs_mut(&machine);
        if !up {
            docs.outbox.push(command);
            return;
        }
        match &command {
            Command::Meta(_) => docs.meta_pending += 1,
            Command::Composer(_) => {
                docs.composer_pending += 1;
                docs.inflight.push(command.clone());
            }
            // No answer of its own: it rides in `inflight` until the composer write behind it is answered.
            Command::WriteStashBlob { .. } => docs.inflight.push(command.clone()),
            _ => {}
        }
        self.writes.push((machine, command));
    }

    /// `machine` reconnected and sent its stored document: the writes of that kind it missed go out in order.
    fn flush_outbox(&mut self, machine: &MachineId, kind: impl Fn(&Command) -> bool) {
        let (held, kept) = std::mem::take(&mut self.docs_mut(machine).outbox).into_iter().partition(kind);
        self.docs_mut(machine).outbox = kept;
        for command in held {
            self.write(machine.clone(), command);
        }
    }

    /// Something goes to Zed, which answers only a failure, so the last one's goes; the ticket this open is known by.
    pub(super) fn opening_zed(&mut self) -> u64 {
        self.take_zed_failure();
        self.zed_opens += 1;
        self.zed_opens
    }

    pub(super) fn take_zed_failure(&mut self) -> Option<Failure> {
        let taken = self.zed_failure.take();
        self.versions.failure += u64::from(taken.is_some());
        taken
    }

    pub(super) fn take_archive_failure(&mut self) -> Option<Failure> {
        let taken = self.archive_failure.take();
        self.versions.failure += u64::from(taken.is_some());
        taken
    }

    /// What became of the open `ticket` names, its failure taken away.
    pub(super) fn answer_zed(&mut self, ticket: u64) -> ZedAnswer {
        if self.zed_opens != ticket {
            return ZedAnswer::Superseded;
        }
        self.take_zed_failure().map_or(ZedAnswer::Waiting, ZedAnswer::Failed)
    }

    /// The writes to send, each with its machine.
    pub(super) fn take_writes(&mut self) -> Vec<(MachineId, Command)> {
        std::mem::take(&mut self.writes)
    }

    /// Whether `row`'s session has a question open that its CLI does not wait on: a prompt sent here has answered it
    /// before its file says so.
    pub fn asks(&self, row: &SessionRow) -> bool {
        let here = self.chat_of(&row.id);
        SessionMeta::open_asks(self.meta.sessions.get(row.id.as_str()), row).any(|ask| !here.is_some_and(|c| c.asks.is_closed(ask)))
    }

    /// What a list outside the sidebar shows `row`'s session doing: waiting for the user while it asks something.
    pub fn shown_state(&self, row: &SessionRow) -> SessionState {
        if self.asks(row) { SessionState::AwaitingInput } else { self.activity_of(&row.id).map_or(row.state, |a| a.state) }
    }

    /// The host activity of `session`, if one runs.
    pub fn activity_of(&self, session: &SessionId) -> Option<&SessionActivity> {
        self.activity.iter().find(|a| a.session == *session)
    }

    pub fn row(&self, session: &SessionId) -> Option<&SessionRow> {
        self.rows.iter().find(|r| r.id == *session)
    }

    /// The name `session` goes by (`display_name`), or its id while the list does not hold it.
    pub fn name_of(&self, session: &SessionId) -> String {
        self.row(session).map_or_else(|| session.to_string(), |r| display_name(r, self.meta.sessions.get(r.id.as_str())).0)
    }

    /// A tag's stored colour, empty for a tag the registry lacks.
    pub fn tag_color(&self, tag: &str) -> &str {
        self.meta.tags.iter().find(|d| d.name.eq_ignore_ascii_case(tag)).map_or("", |d| d.color.as_str())
    }

    /// A window asks `machine` for a new session under `ask`.
    pub(super) fn asking(&mut self, ask: u64, machine: MachineId) {
        self.asked.insert(ask, machine);
    }

    /// A prompt went to `session`: if it is a new one, leaving it no longer lets it go.
    pub(super) fn sent_to(&mut self, session: &SessionId) {
        if self.created.get(session).is_some_and(|c| !c.sent)
            && let Some(made) = Arc::make_mut(&mut self.created).get_mut(session)
        {
            made.sent = true;
        }
    }

    /// The new session `session` leaves if no prompt went to it; true when it did.
    pub(super) fn forget_unsent(&mut self, session: &SessionId) -> bool {
        self.created.get(session).is_some_and(|c| !c.sent) && self.forget_created(|id| id == session)
    }

    /// The new sessions `gone` names leave; true when any did.
    pub(super) fn forget_created(&mut self, gone: impl Fn(&SessionId) -> bool) -> bool {
        if !self.created.keys().any(&gone) {
            return false;
        }
        Arc::make_mut(&mut self.created).retain(|id, _| !gone(id));
        self.versions.outcomes += 1;
        true
    }

    /// A window showed `session` up to its turn at `at_ms`; false when it had been seen that far already.
    pub(super) fn view(&mut self, session: &SessionId, at_ms: i64) -> bool {
        if self.viewed.get(session).is_some_and(|seen| *seen >= at_ms) {
            return false;
        }
        Arc::make_mut(&mut self.viewed).insert(session.clone(), at_ms);
        self.versions.viewed += 1;
        true
    }

    /// The user read the card `call` waits on in `session`; false when that was known.
    pub(super) fn see_call(&mut self, session: &SessionId, call: &str) -> bool {
        if self.seen_calls.get(session).is_some_and(|seen| seen == call) {
            return false;
        }
        Arc::make_mut(&mut self.seen_calls).insert(session.clone(), call.to_owned());
        self.versions.viewed += 1;
        true
    }

    pub fn unread(&self, row: &SessionRow) -> bool {
        unread::is_unread(row, self.viewed.get(&row.id).copied()) && !archived(self.meta.sessions.get(row.id.as_str()), row)
    }

    /// Every listed session with bookmarks, most recently changed first, and its bookmarks in the order added.
    pub fn bookmarked(&self) -> impl Iterator<Item = (&SessionRow, &[String])> {
        self.rows
            .iter()
            .filter_map(|r| Some((r, self.meta.sessions.get(r.id.as_str())?.bookmarks.as_slice())).filter(|(_, b)| !b.is_empty()))
    }

    pub fn preview(&self, session: &SessionId, message: &str) -> Option<&Preview> {
        self.previews.get(session)?.get(message)
    }

    /// Marks the bookmarks with no preview (and, on `retry`, those whose ask failed) as asked and hands back what to ask,
    /// per session; a session with an ask in flight waits for its answer, whose arrival asks again.
    pub(super) fn ask_previews(&mut self, retry: bool) -> Vec<(SessionId, Vec<String>)> {
        let wanted: Vec<(SessionId, Vec<String>)> = self.bookmarked().map(|(r, marks)| (r.id.clone(), marks.to_vec())).collect();
        self.ask_for(wanted, retry)
    }

    /// `machine`'s connection dropped or came back: a preview or a take-back asked over the old one may get no answer,
    /// so both can be asked again.
    fn settle_asks(&mut self, machine: &MachineId) {
        let open = |p: &Preview| matches!(p, Preview::Asked | Preview::Failed);
        let asked = |(id, known): &(&SessionId, &BTreeMap<String, Preview>)| known.values().any(open) && self.machine_of(id) == *machine;
        let unanswered: Vec<SessionId> = self.previews.iter().filter(asked).map(|(id, _)| id.clone()).collect();
        if !unanswered.is_empty() {
            let previews = Arc::make_mut(&mut self.previews);
            for id in &unanswered {
                if let Some(known) = previews.get_mut(id) {
                    known.retain(|_, p| !open(p));
                }
            }
            self.versions.previews += 1;
        }
        let taking = |(id, c): &(&SessionId, &Arc<SessionChat>)| !c.taking.is_empty() && self.machine_of(id) == *machine;
        let taking: Vec<SessionId> = self.chat.iter().filter(taking).map(|(id, _)| id.clone()).collect();
        for id in taking {
            // What was `away` stays so: the host may have given the prompt back before the drop, and says so on reattach.
            self.chat_mut(&id).taking.clear();
        }
    }

    /// `ask_previews` for any messages: the lineage tree's branch points. A machine that is away is not asked until it
    /// is back (`settle_asks`).
    pub(super) fn ask_for(&mut self, wanted: Vec<(SessionId, Vec<String>)>, retry: bool) -> Vec<(SessionId, Vec<String>)> {
        let mut asks = Vec::new();
        for (session, marks) in &wanted {
            if !self.connected(&self.machine_of(session)) {
                continue;
            }
            let known = self.previews.get(session);
            if known.is_some_and(|k| k.values().any(|p| *p == Preview::Asked)) {
                continue;
            }
            let ask = |m: &&String| known.and_then(|k| k.get(*m)).is_none_or(|p| retry && *p == Preview::Failed);
            let new: Vec<String> = marks.iter().filter(ask).cloned().collect();
            if !new.is_empty() {
                asks.push((session.clone(), new));
            }
        }
        let previews = Arc::make_mut(&mut self.previews);
        for (session, messages) in &asks {
            previews.entry(session.clone()).or_default().extend(messages.iter().map(|m| (m.clone(), Preview::Asked)));
        }
        if !asks.is_empty() {
            self.versions.previews += 1;
        }
        asks
    }

    /// A session whose file changed may hold a message it lacked: its missing previews are asked again.
    fn forget_missing_previews(&mut self, rows: &[SessionRow]) {
        let moved = |r: &SessionRow| self.row(&r.id).is_some_and(|was| was.mtime_ms != r.mtime_ms);
        let changed: Vec<&SessionId> = rows.iter().filter(|r| moved(r)).map(|r| &r.id).collect();
        let missing = |id: &&SessionId| self.previews.get(*id).is_some_and(|k| k.values().any(|p| *p == Preview::Missing));
        let changed: Vec<SessionId> = changed.into_iter().filter(missing).cloned().collect();
        if !changed.is_empty() {
            let previews = Arc::make_mut(&mut self.previews);
            for id in &changed {
                if let Some(known) = previews.get_mut(id) {
                    known.retain(|_, p| *p != Preview::Missing);
                }
            }
            self.versions.previews += 1;
        }
    }

    /// A removed bookmark's preview goes; asking again is cheap.
    fn drop_unmarked_previews(&mut self) {
        let meta = Arc::clone(&self.meta);
        let marked = |s: &SessionId, m: &String| meta.sessions.get(s.as_str()).is_some_and(|sm| sm.bookmarks.contains(m));
        let stale = self.previews.iter().any(|(s, known)| known.keys().any(|m| !marked(s, m)));
        if stale {
            let previews = Arc::make_mut(&mut self.previews);
            previews.iter_mut().for_each(|(s, known)| known.retain(|m, _| marked(s, m)));
            previews.retain(|_, known| !known.is_empty());
            self.versions.previews += 1;
        }
    }
}

mod automations;
mod chat;
mod machines;
mod pictures;
mod retitle;
mod stash;
#[cfg(test)]
pub(super) mod tests;
