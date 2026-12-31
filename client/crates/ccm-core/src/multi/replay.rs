//! Subscriptions and unanswered file reads survive reconnect. A queued send can already be ambiguous.
use super::clock::remote_ms;
use ccm_domain::{
    Command, Event, SessionId,
    backend::{
        AutomationsCommand, ChatCommand, ChatEnvelope, ChatEvent, ProjectsCommand, SessionActivity, TitleFailure, TurnImageKey,
        automations::{LogAt, RunsWanted, refused},
        chat::{PromptId, PromptStage, ReturnedPrompt},
        wire::{AUTOMATIONS, Attach, CLAIM_HOSTS, ClientFrame, READ_AT_BOTTOM, WireCommand},
    },
};
use std::collections::{BTreeMap, BTreeSet};

/// Stands in for a window while marks are said and none is open.
const NO_WINDOW: &str = "marks#0";

#[derive(Default)]
struct Window {
    number: Option<i64>,
    listening: bool,
    showing: Option<SessionId>,
    /// `WindowReading`'s last word on `showing`: whether it is at the bottom, and read up to when.
    reading: Option<(bool, i64)>,
    hosted: BTreeSet<SessionId>,
    /// Ended hosts last homed in this window, re-claimed on reconnect so cold unread badges keep their Space.
    remembered: BTreeSet<SessionId>,
}
#[derive(Default)]
pub(super) struct Replay {
    windows: BTreeMap<String, Window>,
    focused: Option<String>,
    /// Sessions whose home the daemon has yet to confirm: until it does, a host listed with no window (as every one is
    /// when a connection opens) has not moved elsewhere.
    claiming: BTreeSet<SessionId>,
    views: BTreeMap<u64, (SessionId, Option<String>)>,
    waiting: BTreeMap<ImageKey, u64>,
    active: BTreeMap<u64, ImageKey>,
    /// How far each session was read (on this Mac's clock) until the daemon's own marks reach that far, whatever became
    /// of the window that read it.
    marks: BTreeMap<SessionId, i64>,
    /// The folders of the `NewSession` asks not answered yet. One asked twice only mints an ID nobody uses.
    asks: BTreeMap<u64, String>,
    /// The automation reads not answered yet: each only says again what the daemon holds.
    runs: BTreeSet<(String, RunsWanted)>,
    logs: BTreeMap<u64, LogAt>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ImageKey {
    Attachment(String),
    Transcript(String),
    TurnImage(TurnImageKey),
    StashBlob(String),
}

impl ImageKey {
    fn command(&self) -> Command {
        match self {
            Self::Attachment(path) => Command::ReadAttachment { path: path.clone() },
            Self::Transcript(path) => Command::ReadImage { path: path.clone() },
            Self::TurnImage(key) => Command::ReadTurnImage { key: key.clone() },
            Self::StashBlob(blob) => Command::ReadStashBlob { blob: blob.clone() },
        }
    }

    fn matches(&self, answer: &Event) -> bool {
        match (self, answer) {
            (Self::Attachment(key), Event::AttachmentRead { path, .. }) | (Self::Transcript(key), Event::ImageRead { path, .. }) => {
                key == path
            }
            (Self::TurnImage(key), Event::TurnImageRead { key: got, .. }) => key == got,
            (Self::StashBlob(key), Event::StashBlobRead { blob, .. }) => key == blob,
            _ => false,
        }
    }
}

impl Replay {
    /// A read asked again while the same one is out runs once more after its answer: the file may have changed since.
    pub(super) fn read(&mut self, id: u64, key: ImageKey) {
        self.waiting.entry(key).or_insert(id);
    }

    pub(super) fn interrupted(&mut self) {
        self.waiting.extend(std::mem::take(&mut self.active).into_iter().map(|(id, key)| (key, id)));
        self.claiming.extend(self.windows.values().flat_map(|w| w.hosted.iter().chain(&w.remembered)).cloned());
    }

    pub(super) fn answered(&mut self, event: &Event) {
        self.active.retain(|_, key| !key.matches(event));
    }

    pub(super) fn automation_read(&mut self, event: &Event) {
        match event {
            Event::AutomationRuns(page) => drop(self.runs.remove(&(page.automation.clone(), page.wanted.clone()))),
            Event::AutomationLog(chunk) if self.logs.get(&chunk.view) == Some(&chunk.at) => drop(self.logs.remove(&chunk.view)),
            _ => {}
        }
    }

    pub(super) fn refused(&mut self, id: u64, message: &str) -> Option<Event> {
        Some(match self.active.remove(&id)? {
            ImageKey::Attachment(path) => Event::AttachmentRead { path, read: Err(message.into()) },
            ImageKey::Transcript(path) => Event::ImageRead { path, read: Err(message.into()) },
            ImageKey::TurnImage(key) => Event::TurnImageRead { key, read: Err(message.into()) },
            ImageKey::StashBlob(blob) => Event::StashBlobRead { blob, read: Err(message.into()) },
        })
    }

    pub(super) fn dispatch(&mut self, tx: &std::sync::mpsc::SyncSender<ClientFrame>) {
        // Three maximum-size images (20 MiB each before base64) leave room in the 128 MiB peer budget.
        while self.active.len() < 3
            && let Some(key) = self.waiting.keys().find(|k| !self.active.values().any(|a| a == *k)).cloned()
            && let Some(op_id) = self.waiting.remove(&key)
        {
            let frame = ClientFrame::Command { op_id, command: Box::new(WireCommand(key.command())) };
            if tx.try_send(frame).is_err() {
                self.waiting.insert(key, op_id);
                break;
            }
            self.active.insert(op_id, key);
        }
    }

    pub(super) fn new(attach: &Attach) -> Self {
        Self { views: attach.views.iter().map(|(view, id, branch)| (*view, (id.clone(), branch.clone()))).collect(), ..Self::default() }
    }

    pub(super) fn observe(&mut self, cmd: &Command) {
        match cmd {
            Command::WindowOpened { key, window_number } => {
                let entry = self.windows.entry(key.clone()).or_default();
                entry.number = window_number.or(entry.number);
            }
            Command::WindowListening { key } => self.windows.entry(key.clone()).or_default().listening = true,
            Command::WindowShows { key, session } => {
                let window = self.windows.entry(key.clone()).or_default();
                window.showing.clone_from(session);
                window.reading = None;
            }
            Command::WindowReading { key, session, at_bottom, seen_ms } => {
                if let Some(window) = self.windows.get_mut(key).filter(|w| w.showing.as_ref() == Some(session)) {
                    window.reading = Some((*at_bottom, *seen_ms));
                    let mark = self.marks.entry(session.clone()).or_insert(*seen_ms);
                    *mark = (*mark).max(*seen_ms);
                }
            }
            Command::WindowFocused { key } => self.focused = Some(key.clone()),
            Command::WindowBlurred { key } | Command::WindowClosed { key } => {
                self.focused.take_if(|k| k == key);
                if matches!(cmd, Command::WindowClosed { .. })
                    && let Some(closed) = self.windows.remove(key)
                {
                    let survivor = self
                        .focused
                        .clone()
                        .filter(|k| self.windows.contains_key(k))
                        .or_else(|| self.windows.iter().find(|(_, w)| w.number.is_some()).map(|(k, _)| k.clone()))
                        .or_else(|| self.windows.keys().next().cloned());
                    if let Some(target) = survivor
                        && let Some(dst) = self.windows.get_mut(&target)
                    {
                        for session in closed.hosted.into_iter().chain(closed.remembered) {
                            if !dst.hosted.contains(&session) {
                                dst.remembered.insert(session);
                            }
                        }
                    }
                }
            }
            Command::ClaimHosts { key, sessions } => {
                if !self.windows.contains_key(key) {
                    return;
                }
                self.claiming.extend(sessions.iter().cloned());
                for (other_key, window) in &mut self.windows {
                    if other_key != key {
                        for session in sessions {
                            window.remembered.remove(session);
                        }
                    }
                }
                if let Some(entry) = self.windows.get_mut(key) {
                    for session in sessions {
                        if !entry.hosted.contains(session) {
                            entry.remembered.insert(session.clone());
                        }
                    }
                }
            }
            Command::OpenTranscript { view, session, branch } => {
                self.views.insert(*view, (session.clone(), branch.clone()));
            }
            Command::CloseTranscript { view } => {
                self.views.remove(view);
            }
            Command::NewSession { cwd, ask } => {
                self.asks.insert(*ask, cwd.clone());
            }
            Command::Automations(AutomationsCommand::Runs { automation, wanted }) => {
                self.runs.insert((automation.clone(), wanted.clone()));
            }
            Command::Automations(AutomationsCommand::Log { view, follow }) => {
                match follow {
                    Some(at) => self.logs.insert(*view, at.clone()),
                    None => self.logs.remove(view),
                };
            }
            _ => {}
        }
    }

    pub(super) fn created(&mut self, ask: u64) {
        self.asks.remove(&ask);
    }

    /// Forgets the asks no connection is coming for, and answers how many there were.
    pub(super) fn give_up_asks(&mut self) -> usize {
        std::mem::take(&mut self.asks).len()
    }

    pub(super) fn activity(&mut self, rows: &[SessionActivity]) {
        let now_hosted: BTreeSet<&SessionId> = rows.iter().map(|r| &r.session).collect();
        for window in self.windows.values_mut() {
            let ended: Vec<SessionId> = window.hosted.extract_if(.., |s| !now_hosted.contains(s)).collect();
            window.remembered.extend(ended);
        }
        for row in rows {
            let home = row.window.as_ref().filter(|key| self.windows.contains_key(*key));
            if home.is_none() && self.claiming.contains(&row.session) {
                continue;
            }
            self.claiming.remove(&row.session);
            for window in self.windows.values_mut() {
                window.hosted.remove(&row.session);
                window.remembered.remove(&row.session);
            }
            if let Some(window) = home.and_then(|key| self.windows.get_mut(key)) {
                window.hosted.insert(row.session.clone());
            }
        }
    }

    /// The daemon's marks are `viewed`, on its own clock.
    pub(super) fn settled(&mut self, viewed: &BTreeMap<SessionId, i64>, offset_ms: i64) {
        self.marks.retain(|session, at| viewed.get(session).is_none_or(|seen| *seen < remote_ms(offset_ms, *at)));
    }

    pub(super) fn deleted(&mut self, sessions: &[SessionId]) {
        self.marks.retain(|session, _| !sessions.contains(session));
        self.claiming.retain(|session| !sessions.contains(session));
        for window in self.windows.values_mut() {
            for session in sessions {
                window.remembered.remove(session);
            }
        }
    }

    pub(super) fn rekey(&mut self, from: &SessionId, to: &SessionId) {
        for window in self.windows.values_mut() {
            if window.hosted.remove(from) {
                window.hosted.insert(to.clone());
            }
            if window.remembered.remove(from) {
                window.remembered.insert(to.clone());
            }
        }
        if self.claiming.remove(from) {
            self.claiming.insert(to.clone());
        }
        if let Some(at) = self.marks.remove(from) {
            let mark = self.marks.entry(to.clone()).or_insert(at);
            *mark = (*mark).max(at);
        }
        for id in self.windows.values_mut().filter_map(|w| w.showing.as_mut()).chain(self.views.values_mut().map(|(id, _)| id)) {
            if id == from {
                id.clone_from(to);
            }
        }
    }

    /// The marks no window's current report covers, said through window `key`, which shows each session in turn.
    fn unsaid(&self, key: &str, offset_ms: i64) -> Vec<Command> {
        let covered = |session: &SessionId, at: i64| {
            let shows = |w: &Window| w.showing.as_ref() == Some(session) && w.reading.is_some_and(|(_, seen)| seen >= at);
            self.windows.values().any(shows)
        };
        let left = self.marks.iter().filter(|(session, at)| !covered(session, **at));
        left.flat_map(|(session, at)| {
            let (key, session) = (key.to_owned(), session.clone());
            let seen_ms = remote_ms(offset_ms, *at);
            [
                Command::WindowShows { key: key.clone(), session: Some(session.clone()) },
                Command::WindowReading { key, session, at_bottom: false, seen_ms },
            ]
        })
        .collect()
    }

    /// `offset_ms` is the machine's `server_now - local_now`.
    pub(super) fn commands(&self, capabilities: &[String], offset_ms: i64) -> Vec<Command> {
        let offers = |capability: &str| capabilities.iter().any(|c| c == capability);
        let (can_claim, reads_at_bottom) = (offers(CLAIM_HOSTS), offers(READ_AT_BOTTOM));
        let mut out = Vec::new();
        let mut visible = BTreeSet::new();
        let teller = self.windows.keys().next().map_or(NO_WINDOW, String::as_str);
        let mut unsaid = if reads_at_bottom { self.unsaid(teller, offset_ms) } else { Vec::new() };
        if self.windows.is_empty() && !unsaid.is_empty() {
            let key = NO_WINDOW.to_owned();
            out.push(Command::WindowOpened { key: key.clone(), window_number: None });
            out.append(&mut unsaid);
            out.push(Command::WindowClosed { key });
        }
        for (key, w) in &self.windows {
            out.push(Command::WindowOpened { key: key.clone(), window_number: w.number });
            if can_claim {
                let sessions: Vec<SessionId> = w.hosted.iter().chain(&w.remembered).cloned().collect();
                if !sessions.is_empty() {
                    out.push(Command::ClaimHosts { key: key.clone(), sessions });
                }
            }
            if w.listening {
                out.push(Command::WindowListening { key: key.clone() });
            }
            let told = !unsaid.is_empty();
            out.append(&mut unsaid);
            if told && w.showing.is_none() {
                out.push(Command::WindowShows { key: key.clone(), session: None });
            }
            if let Some(id) = &w.showing {
                visible.insert(id);
                out.push(Command::WindowShows { key: key.clone(), session: Some(id.clone()) });
                if let Some((at_bottom, seen_ms)) = w.reading.filter(|_| reads_at_bottom) {
                    let seen_ms = remote_ms(offset_ms, seen_ms);
                    out.push(Command::WindowReading { key: key.clone(), session: id.clone(), at_bottom, seen_ms });
                }
            }
        }
        if let Some(key) = &self.focused {
            out.push(Command::WindowFocused { key: key.clone() });
        }
        for (&view, (id, branch)) in &self.views {
            out.push(Command::OpenTranscript { view, session: id.clone(), branch: branch.clone() });
            visible.insert(id);
        }
        for session in visible {
            for command in [ChatCommand::Snapshot, ChatCommand::TakeReturned] {
                out.push(Command::Chat { session: session.clone(), window: String::new(), command });
            }
        }
        if offers(AUTOMATIONS) {
            let runs = self.runs.iter().cloned().map(|(automation, wanted)| AutomationsCommand::Runs { automation, wanted });
            let logs = self.logs.iter().map(|(&view, at)| AutomationsCommand::Log { view, follow: Some(at.clone()) });
            out.extend(runs.chain(logs).map(Command::Automations));
        }
        out.extend(self.asks.iter().map(|(&ask, cwd)| Command::NewSession { cwd: cwd.clone(), ask }));
        out
    }
}

pub(super) struct Pending {
    pub session: SessionId,
    id: PromptId,
    draft: ReturnedPrompt,
}

impl Pending {
    pub(super) fn from(cmd: &Command) -> Option<Self> {
        let Command::Chat { session, command: ChatCommand::Send { prompt, text, images, .. }, .. } = cmd else { return None };
        Some(Self { session: session.clone(), id: prompt.clone(), draft: ReturnedPrompt { text: text.clone(), images: images.clone() } })
    }

    pub(super) fn returned(self, reason: &str) -> impl Iterator<Item = Event> {
        let Self { session, id, draft } = self;
        [
            ChatEvent::Prompt { prompt: id.clone(), stage: PromptStage::Cancelled },
            ChatEvent::Returned { owner: None, returned: vec![draft], prompts: vec![id] },
            ChatEvent::Refused { what: "send".into(), reason: reason.into() },
        ]
        .into_iter()
        .map(move |event| Event::Chat(ChatEnvelope { session: session.clone(), host: 0, seq: 0, event }))
    }
}

/// A numbered request one window waits on, answered by an event under its `ask`: refused when no answer can come.
pub(super) enum Ask {
    Todo { ask: u64 },
    Project(ProjectsCommand),
    Automation { ask: u64 },
    Fork { from: SessionId, ask: u64 },
    Title { session: SessionId, ask: u64 },
}

impl Ask {
    pub(super) fn from(cmd: &Command) -> Option<Self> {
        match cmd {
            Command::Todo { ask, .. } => Some(Self::Todo { ask: *ask }),
            Command::Projects(command @ ProjectsCommand::Act { .. }) => Some(Self::Project(command.clone())),
            Command::Automations(AutomationsCommand::Act { ask, .. }) => Some(Self::Automation { ask: *ask }),
            Command::Fork { session, ask, .. } => Some(Self::Fork { from: session.clone(), ask: *ask }),
            Command::RegenerateTitle { session, ask, .. } => Some(Self::Title { session: session.clone(), ask: *ask }),
            _ => None,
        }
    }

    pub(super) fn rekey(&mut self, from: &SessionId, to: &SessionId) {
        if let Self::Fork { from: id, .. } | Self::Title { session: id, .. } = self
            && id == from
        {
            id.clone_from(to);
        }
    }

    pub(super) fn answered_by(&self, event: &Event) -> bool {
        match (self, event) {
            (Self::Todo { ask }, Event::TodoResult { ask: got, .. })
            | (Self::Project(ProjectsCommand::Act { ask, .. }), Event::ProjectAction { ask: got, .. })
            | (Self::Automation { ask }, Event::AutomationAction { ask: got, .. })
            | (Self::Fork { ask, .. }, Event::Forked { ask: got, .. })
            | (Self::Title { ask, .. }, Event::TitleRegenerated { ask: got, .. }) => ask == got,
            _ => false,
        }
    }

    pub(super) fn refusal(self, why: &str) -> Event {
        match self {
            Self::Todo { ask } => Event::TodoResult {
                ask,
                outcome: ccm_domain::backend::TodoOutcome::Failed { error: format!("{why}. Check the refreshed backlog before retrying.") },
            },
            Self::Project(command) => command.refusal(why),
            Self::Automation { ask } => refused(ask, why),
            Self::Fork { from, ask } => Event::Forked { from, ask, made: Err(why.to_owned()) },
            Self::Title { session, ask } => Event::TitleRegenerated { session, ask, title: Err(TitleFailure::Failed(why.to_owned())) },
        }
    }
}

#[cfg(test)]
mod tests;
