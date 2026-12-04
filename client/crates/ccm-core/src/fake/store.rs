//! `FakeBackend`'s in-memory store, the fake of `store` and `persist` together: the listed rows, each file's header
//! with its turns on the fake `Disk` (so what a scripted CLI writes is what a view opens and its tail follows), meta
//! under the same 3-way merge and rev as `persist::MetaStore`, the composer's drafts and picks as `persist::ComposerStore`
//! keeps them, settings, lineage, global find, fork and delete.
//!
//! A row's state is never stored: it is the hosts' last `Event::Activity` for the session, else idle, as discovery
//! sees a file with no live host.

mod find;
mod fork;
mod previews;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::mpsc::Receiver;

use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::composer::{ComposerCommand, ComposerDoc};
use ccm_domain::backend::meta::{MetaCommand, MetaDoc};
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::transcript::{Block, Transcript, TranscriptDelta, Turn, TurnKind, TurnStats};
use ccm_domain::{Event, LineageRefs, Provider, SessionId, SessionRow, SessionState};

use super::data::{ScenarioData, hands_over, latest_prompt};
use super::disk::{Disk, DiskTail, apply_delta};
use crate::real::find_program;

/// The one `agy` the fake's machine has, in an install folder the lookup falls back to.
pub const FAKE_AGY: &str = "/usr/local/bin/agy";

/// What a delete does: the sessions to remove (with the window owning an idle host to close first), and the refusals.
#[derive(Default)]
pub(super) struct DeletePlan {
    pub(super) go: Vec<(SessionId, Option<String>)>,
    pub(super) refused: Vec<(SessionId, String)>,
}

pub(super) struct Store {
    disk: Disk,
    /// Told of every write to `disk`.
    written: Receiver<SessionId>,
    /// Most recently changed first.
    rows: Vec<SessionRow>,
    /// Each listed session's transcript header; its turns are the disk's.
    headers: BTreeMap<SessionId, Transcript>,
    branches: Vec<Transcript>,
    meta: MetaDoc,
    rev: u64,
    composer: ComposerDoc,
    composer_rev: u64,
    settings: Config,
    activity: Vec<SessionActivity>,
    /// The list changed since it was last sent.
    relist: bool,
    /// Sessions `NewSession` minted that no file holds yet: provider and working folder.
    minted: BTreeMap<SessionId, (Provider, String)>,
    /// Each open view's session and the tail following it.
    views: BTreeMap<u64, (SessionId, DiskTail)>,
    images: BTreeMap<String, ImageAttachment>,
}

impl Store {
    /// `data`'s rows, headers, branches, meta and settings, over `disk` (which holds `data`'s files).
    pub(super) fn new(data: &ScenarioData, disk: Disk) -> Store {
        let headers = data.transcripts.iter().map(|(id, t)| (id.clone(), Transcript { turns: Vec::new(), ..t.clone() })).collect();
        Store {
            written: disk.watch(),
            disk,
            rows: data.rows.clone(),
            headers,
            branches: data.branches.clone(),
            meta: data.meta.clone(),
            rev: 0,
            composer: data.composer.clone(),
            composer_rev: 0,
            settings: data.settings.clone(),
            activity: Vec::new(),
            relist: false,
            minted: BTreeMap::new(),
            views: BTreeMap::new(),
            images: data.images.clone(),
        }
    }

    /// `Event::ImageRead`: the image file at `path`, or `not_found`.
    pub(super) fn read_image(&self, path: String) -> Event {
        let read = self.images.get(&path).cloned().ok_or_else(|| "not_found".to_owned());
        Event::ImageRead { path, read }
    }

    /// Every listed session, most recently changed first, in its host's state.
    pub(super) fn rows(&self) -> Vec<SessionRow> {
        let state = |id: &SessionId| self.activity.iter().find(|a| a.session == *id).map_or(SessionState::Idle, |a| a.state);
        self.rows.iter().map(|r| SessionRow { state: state(&r.id), ..r.clone() }).collect()
    }

    /// `Event::Sessions`, now sent.
    pub(super) fn listed(&mut self) -> Event {
        self.relist = false;
        Event::Sessions(self.rows())
    }

    /// `Event::Tools`: every tool the listed sessions' turns call, most used first, ties by name.
    pub(super) fn tools(&self) -> Event {
        let mut counts: BTreeMap<String, u64> = BTreeMap::new();
        for row in &self.rows {
            for turn in self.disk.turns(&row.id) {
                let TurnKind::Assistant { blocks, .. } = &turn.kind else { continue };
                for block in blocks {
                    if let Block::ToolCall { name, .. } = block {
                        *counts.entry(name.clone()).or_default() += 1;
                    }
                }
            }
        }
        let mut tools: Vec<(String, u64)> = counts.into_iter().collect();
        tools.sort_by_key(|t| std::cmp::Reverse(t.1));
        Event::Tools { tools }
    }

    /// `Event::Sessions` when the list changed since it was last sent.
    pub(super) fn relisted(&mut self) -> Option<Event> {
        self.relist.then(|| self.listed())
    }

    /// The hosts' last `Event::Activity`.
    pub(super) fn activity(&self) -> &[SessionActivity] {
        &self.activity
    }

    /// Notes what an event of the hosts means for the store: a session's state is part of its row.
    pub(super) fn heard(&mut self, event: &Event) {
        match event {
            Event::Activity(now) => {
                self.activity.clone_from(now);
                self.relist = true;
            }
            Event::SessionCreated { session, provider, cwd, .. } => {
                self.minted.insert(session.clone(), (*provider, cwd.clone()));
            }
            Event::SessionRekeyed { from, to } => {
                if let Some(made) = self.minted.remove(from) {
                    self.minted.insert(to.clone(), made);
                }
            }
            _ => {}
        }
    }

    /// Takes in every write since the last call, as discovery and the open views' tails would: a delta per view of a
    /// changed file, rows brought up to date, and a minted session listed once its file has a turn.
    pub(super) fn follow(&mut self, out: &mut Vec<Event>) {
        let written: BTreeSet<SessionId> = self.written.try_iter().collect();
        for session in &written {
            if self.grew(session) {
                self.relist = true;
            }
        }
        for (view, (session, tail)) in &mut self.views {
            if written.contains(session)
                && let Some(delta) = tail.step(&self.disk)
            {
                out.push(Event::TranscriptDelta { view: *view, delta });
            }
        }
    }

    /// `session`'s file changed: its row follows it, or a minted session's first write lists it. Whether it was listed.
    fn grew(&mut self, session: &SessionId) -> bool {
        let turns = self.disk.turns(session);
        if let Some(row) = self.rows.iter_mut().find(|r| r.id == *session) {
            refresh(row, &turns);
            self.rows.sort_by_key(|r| std::cmp::Reverse(r.mtime_ms));
            return false;
        }
        let Some((provider, cwd)) = self.minted.remove(session).filter(|_| !turns.is_empty()) else { return false };
        let project = cwd.rsplit('/').find(|part| !part.is_empty()).unwrap_or(&cwd).to_owned();
        let file_path = match provider {
            Provider::Claude => format!("/fake/home/.claude/projects/{}/{session}.jsonl", cwd.replace('/', "-")),
            Provider::Agy => format!("/fake/home/.gemini/antigravity-cli/conversations/{session}.db"),
        };
        let title = latest_prompt(&turns).unwrap_or_else(|| "New session".to_owned());
        let mut row = SessionRow {
            id: session.clone(),
            title: ccm_domain::naming::truncate_title(&title),
            project,
            state: SessionState::Idle,
            provider,
            cwd: Some(cwd),
            git_branch: None,
            file_path,
            mtime_ms: 0,
            last_event_ms: None,
            latest_prompt: None,
            awaiting_input: false,
            total_tokens: 0,
            lineage: LineageRefs::default(),
        };
        refresh(&mut row, &turns);
        let header = header(&row);
        self.headers.insert(session.clone(), header);
        self.rows.insert(0, row);
        true
    }

    /// Lists `rows` (replacing any listed under the same id), as a discovery that found them would.
    pub(super) fn list(&mut self, rows: Vec<SessionRow>) {
        for row in rows {
            self.headers.entry(row.id.clone()).or_insert_with(|| header(&row));
            match self.rows.iter_mut().find(|r| r.id == row.id) {
                Some(listed) => *listed = row,
                None => self.rows.push(row),
            }
        }
        self.rows.sort_by_key(|r| std::cmp::Reverse(r.mtime_ms));
        self.relist = true;
    }

    /// Writes `delta` onto `session`'s file, as a CLI appending to it would.
    pub(super) fn write(&self, session: &SessionId, delta: &TranscriptDelta) {
        self.disk.write(session, |turns| apply_delta(turns, delta));
    }

    /// `Command::OpenTranscript`: the file at its tip, followed as `view` until closed; a rewound branch is read-only.
    pub(super) fn open(&mut self, view: u64, session: &SessionId, branch: Option<&str>) -> Event {
        self.views.remove(&view);
        let failed = |error: String| Event::Failed { what: "open transcript".to_owned(), error };
        if let Some(leaf) = branch {
            let found = self.branches.iter().find(|b| b.session == *session && b.branch.as_deref() == Some(leaf));
            return found.map_or_else(
                || failed(format!("{session} has no branch ending at {leaf}")),
                |b| Event::Transcript { view, transcript: b.clone() },
            );
        }
        let header = match (self.headers.get(session), self.minted.get(session)) {
            (Some(header), _) => header.clone(),
            (None, Some((provider, _))) => Transcript {
                session: session.clone(),
                provider: *provider,
                title: String::new(),
                latest_prompt: None,
                turns: Vec::new(),
                branch: None,
                stats: TurnStats::default(),
            },
            (None, None) => return failed(format!("no session {session} is listed")),
        };
        let tail = DiskTail::new(&self.disk, session.clone());
        let transcript = Transcript { turns: tail.turns().to_vec(), ..header };
        self.views.insert(view, (session.clone(), tail));
        Event::Transcript { view, transcript }
    }

    pub(super) fn close(&mut self, view: u64) {
        self.views.remove(&view);
    }

    /// `Command::Composer` at `now_ms`: the stored document after the command (a load sweeps), its rev raised when it
    /// changed.
    pub(super) fn composer(&mut self, command: ComposerCommand, now_ms: i64) -> Event {
        let next = match command {
            ComposerCommand::Load => self.composer.swept(now_ms),
            edit => self.composer.edited(edit, now_ms),
        };
        if next != self.composer {
            self.composer = next;
            self.composer_rev += 1;
        }
        Event::Composer { rev: self.composer_rev, doc: self.composer.clone() }
    }

    /// The stored drafts and picks.
    pub(super) fn composer_doc(&self) -> &ComposerDoc {
        &self.composer
    }

    /// `Command::Meta`: the stored document after the command, its rev raised when it changed.
    pub(super) fn meta(&mut self, command: MetaCommand) -> Event {
        let next = crate::persist::edited(&self.meta, command);
        if next != self.meta {
            self.meta = next;
            self.rev += 1;
        }
        Event::Meta { rev: self.rev, doc: self.meta.clone() }
    }

    pub(super) fn settings(&self) -> Event {
        Event::Settings(self.settings.clone())
    }

    /// Replaces the whole document, clamped as a load would read it back.
    pub(super) fn save_settings(&mut self, config: Config) -> Event {
        self.settings = config.clamped();
        self.settings()
    }

    /// `Event::AgyProgram`: the real lookup, over a fake machine whose only `agy` is `FAKE_AGY`.
    pub(super) fn agy_program(&self, home: &Path) -> Event {
        let found = find_program("agy", &self.settings.sessions.agy.binary_path, Some(home), None, |p| p == Path::new(FAKE_AGY));
        Event::AgyProgram { found: found.map(|f| f.program.display().to_string()) }
    }

    pub(super) fn lineage(&self, session: &SessionId) -> Event {
        Event::Lineage { session: session.clone(), nodes: ccm_domain::lineage::build_tree(&self.rows, session) }
    }

    /// Splits `sessions` into those to delete, each with the window owning its idle host (to close first), and those
    /// refused: not listed, or busy.
    pub(super) fn delete_plan(&self, sessions: &[SessionId]) -> DeletePlan {
        let mut plan = DeletePlan::default();
        for session in sessions {
            let host = self.activity.iter().find(|a| a.session == *session);
            if !self.rows.iter().any(|r| r.id == *session) {
                plan.refused.push((session.clone(), format!("no session {session} is listed")));
            } else if host.is_some_and(|h| h.state.is_busy()) {
                plan.refused.push((session.clone(), "the session is running or waits for an answer; stop it first".to_owned()));
            } else {
                plan.go.push((session.clone(), host.and_then(|h| h.window.clone())));
            }
        }
        plan
    }

    /// Removes each session's row, file and open views; the ones removed.
    pub(super) fn delete(&mut self, sessions: &[SessionId]) -> Vec<SessionId> {
        let mut gone = Vec::new();
        for session in sessions {
            let Some(at) = self.rows.iter().position(|r| r.id == *session) else { continue };
            self.rows.remove(at);
            self.headers.remove(session);
            self.disk.remove(session);
            self.views.retain(|_, (s, _)| s != session);
            gone.push(session.clone());
        }
        gone
    }
}

/// `row` brought up to date with its file's `turns`.
fn refresh(row: &mut SessionRow, turns: &[Turn]) {
    if let Some(at) = turns.iter().rev().find_map(|t| t.at_ms) {
        row.last_event_ms = Some(at);
        row.mtime_ms = row.mtime_ms.max(at);
    }
    row.latest_prompt = latest_prompt(turns).or(row.latest_prompt.take());
    row.awaiting_input = hands_over(turns);
}

/// The header a listed row's transcript opens under.
fn header(row: &SessionRow) -> Transcript {
    Transcript {
        session: row.id.clone(),
        provider: row.provider,
        title: row.title.clone(),
        latest_prompt: row.latest_prompt.clone(),
        turns: Vec::new(),
        branch: None,
        stats: TurnStats::default(),
    }
}
