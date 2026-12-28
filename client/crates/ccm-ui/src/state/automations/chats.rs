//! The conversations held in an automation's workspace: which they are, what they do now, and the way into one or a new one.

use std::collections::BTreeMap;

use ccm_domain::backend::projects::Place;
use ccm_domain::workers::WorkerTally;
use ccm_domain::{MachineId, SessionId, SessionRow};

use crate::chat::activity::row_line;
use crate::list::filter::last_turn_ms;
use crate::state::State;
use crate::tokens::glyphs::Status;

impl State {
    /// The workspace `r` is a conversation of; a run's session is its run's instead, and an attached worker its owner's.
    fn chat_workspace<'a>(&'a self, r: &'a SessionRow) -> Option<&'a str> {
        let workspace = match (&r.automation, self.place_of(r)) {
            (Some(of), _) => of.run.is_none().then_some(of.id.as_str()),
            (None, Place::Workspace(w)) => Some(w.id.as_str()),
            (None, _) => None,
        };
        workspace.filter(|_| !self.workers.graph().is_attached(&r.id))
    }

    /// The conversations held in the automation's workspace, newest first.
    pub fn automation_chats(&self, automation: &str) -> Vec<&SessionRow> {
        let mut chats: Vec<&SessionRow> = self.data.rows.iter().filter(|r| self.chat_workspace(r) == Some(automation)).collect();
        chats.sort_by_key(|r| std::cmp::Reverse(last_turn_ms(r)));
        chats
    }

    /// What each workspace's conversations do, counted as an owner's workers are; one that asks always needs the user.
    pub fn chat_tallies(&self) -> BTreeMap<&str, WorkerTally> {
        let mut tallies: BTreeMap<&str, WorkerTally> = BTreeMap::new();
        if self.automations().is_empty() {
            return tallies;
        }
        for r in self.data.rows.iter() {
            let Some(workspace) = self.chat_workspace(r) else { continue };
            let tally = tallies.entry(workspace).or_default();
            tally.total += 1;
            match self.row_status(r) {
                Status::Running => tally.running += 1,
                Status::Background => tally.background += 1,
                Status::Waiting => (tally.waiting, tally.escalated) = (tally.waiting + 1, tally.escalated + 1),
                Status::Unread | Status::Idle | Status::Offline => {}
            }
        }
        tallies
    }

    /// The step `r`'s turn is at (`Running Bash`); a retry's countdown is left to the session's own clock.
    pub fn chat_step(&self, r: &SessionRow) -> Option<String> {
        let chat = self.data.chat_of(&r.id)?;
        let line = row_line(chat.activity.as_ref(), chat.phase, chat.run, r.provider, self.shared.now_ms())?;
        (line.ended.is_none() && line.countdown.is_none()).then_some(line.phrase)
    }

    pub fn older_chats_open(&self) -> bool {
        self.automations.older_chats
    }

    pub fn fold_older_chats(&mut self) {
        self.automations.older_chats = !self.automations.older_chats;
    }

    /// Another conversation in the automation's workspace, as + New session asks.
    pub fn new_chat(&mut self) {
        let Some(page) = self.automations.page.clone() else { return };
        let Some(path) = self.automation_workspace(page.automation()).map(|w| w.path.clone()) else { return };
        self.close_menu();
        self.new_session_on(&MachineId::Local, &path);
        self.automations.asking = Some(page);
    }

    /// The new session asked for from a page opens with that page behind it.
    pub(in crate::state) fn made_from_page(&mut self, session: &SessionId) {
        if let Some(page) = self.automations.asking.take() {
            self.automations.from = Some((session.clone(), page));
        }
    }

    /// The conversation that sets a draft up: the newest in its workspace, else a new one.
    pub fn open_setup_chat(&mut self, automation: &str) {
        match self.automation_chats(automation).first().map(|r| r.id.clone()) {
            Some(newest) => self.open_from_page(&newest),
            None => self.new_chat(),
        }
    }
}
