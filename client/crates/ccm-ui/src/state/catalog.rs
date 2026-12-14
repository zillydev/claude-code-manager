//! Everything the backend reported that is addressed to no one window, as every window reads it: one `Data` behind
//! the shared lock, each part with its own version, so a window copies it (cheap `Arc` clones) only when a part it
//! has not seen changed. Bookmark previews are asked for from here too, so windows never ask twice.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::Arc;

use ccm_core::persist::edited;
use ccm_domain::backend::chat::{ChatEvent, ChatInfo};
use ccm_domain::backend::{ComposerCommand, ComposerDoc, Config, MessagePreview, MetaCommand, MetaDoc, SessionActivity};
use ccm_domain::lineage::LineageNode;
use ccm_domain::machines::host::Floors;
use ccm_domain::{Event, Provider, SessionId, SessionRow};

use super::names::display_name;
use crate::list::unread::{self, Viewed};
pub use chat::{Handed, SessionChat};
pub use pictures::Picture;
pub use retitle::Retitle;

/// Each part's count of changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Versions {
    pub sessions: u64,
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
}

/// `Event::Failed`'s `what` for message previews.
const PREVIEWS_FAILURE: &str = "message previews";
/// `Event::Failed`'s `what` for a settings save.
pub const SETTINGS_FAILURE: &str = "save settings";
/// `Event::Failed`'s `what` for a meta write.
pub const META_FAILURE: &str = "meta";
/// `Event::Failed`'s `what` for a drafts or picks write.
const COMPOSER_FAILURE: &str = "composer";
/// The failure an `Event::TranscriptFailed` shows.
const OPEN_FAILURE: &str = "open transcript";
/// How many fork answers the catalog keeps for their windows to find: more than ever wait at once.
const FORKS_KEPT: usize = 16;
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

/// A session `NewSession` minted: the ask it answered, the CLI its first send chose (the start screen's tab, named to
/// core with `SetProvider`), its folder and the branch checked out there, and whether a prompt went to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Created {
    pub ask: u64,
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

#[derive(Clone, Debug, Default)]
pub struct Data {
    /// Most recently changed first.
    pub rows: Arc<Vec<SessionRow>>,
    pub activity: Arc<Vec<SessionActivity>>,
    pub warnings: Arc<Vec<String>>,
    /// Every tool the sessions called, most used first.
    pub tools: Arc<Vec<(String, u64)>>,
    /// The stored meta with this app's writes not yet answered already applied.
    pub meta: Arc<MetaDoc>,
    /// The stored meta's rev; an older one arriving late never replaces a newer.
    pub meta_rev: Option<u64>,
    /// Meta loads and writes sent and not yet answered; `meta` already holds their edits, so only the last answer
    /// replaces it.
    meta_pending: usize,
    /// `None` until the first `Settings`: nothing may save settings before then, or it would overwrite the file.
    pub settings: Option<Arc<Config>>,
    /// Saves sent and not yet answered; `settings` already holds the newest, so only the last answer replaces it.
    settings_pending: usize,
    /// The program new sessions of a provider whose binary Settings names run under the stored settings, or why none
    /// would; absent until the backend says.
    pub programs: BTreeMap<Provider, Result<String, String>>,
    /// Per session, per message uuid: only bookmarked messages'.
    pub previews: Arc<BTreeMap<SessionId, BTreeMap<String, Preview>>>,
    /// The image files replies name, by path: asked for once app-wide.
    pub pictures: Arc<BTreeMap<String, Picture>>,
    pub lineage: Arc<BTreeMap<SessionId, Vec<LineageNode>>>,
    /// The last `DELETES_KEPT` delete answers, numbered from 1 in the order they came, so a window reads every one
    /// that came since it last looked even when several fold between two of its frames.
    pub deleted: Arc<VecDeque<(u64, Arc<Deleted>)>>,
    /// Every new session no list holds yet, by id (its new one once the CLI renames it), until a list holds it, it is
    /// deleted, or the window that showed it leaves it before any prompt went to it.
    pub created: Arc<BTreeMap<SessionId, Created>>,
    /// What each provider's CLI last said it offers (`Event::ProviderInfo`).
    pub infos: Arc<BTreeMap<Provider, ChatInfo>>,
    /// This app's `NewSession` asks not yet answered.
    asked: BTreeSet<u64>,
    /// The latest forks' answers by ask: the session each made, or why it failed.
    pub forked: Arc<BTreeMap<u64, Result<SessionId, String>>>,
    /// Sessions the CLI renamed, old id to new.
    pub rekeyed: Arc<BTreeMap<SessionId, SessionId>>,
    /// Every session's host events, folded once (`chat::SessionChat`) past the floors that drop stale ones.
    pub chat: Arc<BTreeMap<SessionId, Arc<SessionChat>>>,
    chat_floors: Floors,
    /// The stored drafts and picks with this app's writes not yet answered already applied.
    pub composer: Arc<ComposerDoc>,
    composer_pending: usize,
    composer_out: Vec<ComposerCommand>,
    /// The backend's clock as the last drain read it, which folded events are stamped with.
    pub(super) now_ms: i64,
    /// The last command that failed; a fresh session list clears it.
    pub failure: Option<Failure>,
    /// What every window has shown of each session (`list::unread`), seeded by the first list.
    pub viewed: Arc<Viewed>,
    /// Each session's regenerated title while out or failed (`retitle`).
    pub titles: Arc<BTreeMap<SessionId, Retitle>>,
    /// Titles answered and not yet stored as aliases, which the shared state sends once the fold is done.
    named: Vec<(SessionId, String)>,
    /// Forks this app run made, until their first model turn ends (`retitle`); never stored, so a restart never asks.
    armed: HashSet<SessionId>,
    /// Armed forks whose turn ended, for the shared state to ask quietly once the fold is done.
    quiet_wanted: Vec<SessionId>,
    pub versions: Versions,
}

impl Data {
    /// Folds `event` in, or hands it back when it is addressed to a window (a link's target, a transcript view's).
    pub(super) fn absorb(&mut self, event: Event) -> Option<Event> {
        let v = &mut self.versions;
        match event {
            Event::Sessions(rows) => {
                if v.sessions == 0 {
                    self.viewed = Arc::new(unread::seed(&rows));
                    v.viewed += 1;
                }
                self.forget_missing_previews(&rows);
                self.forget_created(|id| rows.iter().any(|r| r.id == *id));
                let v = &mut self.versions;
                self.rows = Arc::new(rows);
                v.sessions += 1;
                if self.failure.take().is_some() {
                    v.failure += 1;
                }
            }
            Event::Activity(activity) => {
                self.activity = Arc::new(activity);
                v.activity += 1;
            }
            Event::Warnings(warnings) => {
                self.warnings = Arc::new(warnings);
                v.warnings += 1;
            }
            Event::Tools { tools } => {
                self.tools = Arc::new(tools);
                v.tools += 1;
            }
            Event::Program { provider, found } => {
                self.programs.insert(provider, found);
                v.programs += 1;
            }
            Event::ProviderInfo { info } => self.stand_in(&info),
            Event::Meta { rev, doc } => {
                self.meta_pending = self.meta_pending.saturating_sub(1);
                if self.meta_pending == 0 && self.meta_rev.is_none_or(|seen| rev >= seen) {
                    self.meta = Arc::new(doc);
                    self.meta_rev = Some(rev);
                    v.meta += 1;
                    self.drop_unmarked_previews();
                }
            }
            Event::Settings(config) => {
                self.settings_pending = self.settings_pending.saturating_sub(1);
                if self.settings_pending == 0 {
                    self.settings = Some(Arc::new(config));
                    v.settings += 1;
                }
            }
            Event::MessagePreviews { session, previews } => {
                let known = Arc::make_mut(&mut self.previews).entry(session).or_default();
                known.extend(previews.into_iter().map(|p| (p.message_uuid.clone(), Preview::Ready(p))));
                // One ask per session is in flight, so what it asked and did not get is not in the file.
                known.values_mut().filter(|p| **p == Preview::Asked).for_each(|p| *p = Preview::Missing);
                v.previews += 1;
            }
            Event::ImageRead { path, read } => {
                Arc::make_mut(&mut self.pictures).insert(path, read.map_or_else(Picture::Missing, Picture::Read));
                v.pictures += 1;
            }
            Event::Lineage { session, nodes } => {
                Arc::make_mut(&mut self.lineage).insert(session, nodes);
                v.lineage += 1;
            }
            Event::TitleRegenerated { session, ask, title } => self.retitled(session, ask, title),
            Event::Deleted { sessions, refused, warnings } => {
                self.forget_created(|id| sessions.contains(id));
                self.forget_titles(&sessions);
                let deleted = Arc::make_mut(&mut self.deleted);
                let number = deleted.back().map_or(1, |(n, _)| n + 1);
                deleted.push_back((number, Arc::new(Deleted { sessions, refused, warnings })));
                if deleted.len() > DELETES_KEPT {
                    deleted.pop_front();
                }
                self.versions.outcomes += 1;
            }
            Event::SessionCreated { session, cwd, branch, ask } => {
                // Every ask is this app's own (`asking`), so one it never made answers nothing here.
                if self.asked.remove(&ask) {
                    Arc::make_mut(&mut self.created).insert(session, Created { ask, provider: None, cwd, branch, sent: false });
                    v.outcomes += 1;
                }
            }
            Event::Forked { ask, made, .. } => {
                if let Ok(fork) = &made {
                    self.arm_title(fork.clone());
                }
                let forked = Arc::make_mut(&mut self.forked);
                forked.insert(ask, made);
                while forked.len() > FORKS_KEPT {
                    forked.pop_first();
                }
                self.versions.outcomes += 1;
            }
            Event::SessionRekeyed { from, to } => {
                self.rekey_chat(&from, &to);
                self.rekey_title(&from, &to);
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
                Arc::make_mut(&mut self.rekeyed).insert(from, to);
                self.versions.outcomes += 1;
            }
            Event::Chat(envelope) => {
                if self.chat_floors.admit(&envelope) {
                    let ultracode = match &envelope.event {
                        ChatEvent::Settings(applied) => applied.ultracode,
                        _ => None,
                    };
                    let unspawned = matches!(&envelope.event, ChatEvent::Exit { exit } if exit.spawn_failed);
                    let model_turn = matches!(&envelope.event, ChatEvent::TurnEnded { local: false, .. });
                    let session = Arc::make_mut(Arc::make_mut(&mut self.chat).entry(envelope.session.clone()).or_default());
                    let before = SessionChat::moves_host_facts(&envelope.event).then(|| session.host_facts());
                    session.apply(envelope.event, self.now_ms);
                    v.chat += 1;
                    if before.is_some_and(|b| b != session.host_facts()) {
                        v.hosts += 1;
                    }
                    if model_turn {
                        self.model_turn_ended(&envelope.session);
                    }
                    self.follow_ultracode(&envelope.session, ultracode);
                    if unspawned {
                        self.unsend(&envelope.session);
                    }
                }
            }
            Event::Composer { doc, .. } => {
                self.composer_pending = self.composer_pending.saturating_sub(1);
                if self.composer_pending == 0 {
                    self.composer = Arc::new(doc);
                    v.composer += 1;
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
                if what == META_FAILURE {
                    self.meta_pending = self.meta_pending.saturating_sub(1);
                }
                if what == COMPOSER_FAILURE {
                    self.composer_pending = self.composer_pending.saturating_sub(1);
                }
                self.failure = Some(Failure { what, error });
                v.failure += 1;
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
            | Event::TranscriptDelta { .. }) => {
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

    /// A meta load or write was sent: every window shows its edit at once, and an edit made before the answer builds on
    /// it.
    pub(super) fn sending_meta(&mut self, command: &MetaCommand) {
        // An alias written by any other hand than the title's own answer ends a title still out for it.
        if let MetaCommand::SetAlias { session, .. } = command {
            self.end_title(session, false);
        }
        if *command != MetaCommand::Load {
            self.meta = Arc::new(edited(&self.meta, command.clone()));
            self.versions.meta += 1;
            self.drop_unmarked_previews();
        }
        self.meta_pending += 1;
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
        self.meta.tags.iter().find(|d| d.name == tag).map_or("", |d| d.color.as_str())
    }

    /// A window asks for a new session under `ask`.
    pub(super) fn asking(&mut self, ask: u64) {
        self.asked.insert(ask);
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

    pub fn unread(&self, row: &SessionRow) -> bool {
        unread::is_unread(row, self.viewed.get(&row.id).copied())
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

    /// `ask_previews` for any messages: the lineage tree's branch points.
    pub(super) fn ask_for(&mut self, wanted: Vec<(SessionId, Vec<String>)>, retry: bool) -> Vec<(SessionId, Vec<String>)> {
        let mut asks = Vec::new();
        for (session, marks) in &wanted {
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

mod chat;
mod pictures;
mod retitle;
#[cfg(test)]
pub(super) mod tests;
