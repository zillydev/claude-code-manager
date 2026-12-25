//! The background tasks' panel over the activity row's chip (⌥J or the chip): it opens with the box keeping focus, so
//! ↑/↓ move its highlight and ⌘⌫ stops the highlighted task while every other key types; Esc, a press outside, a card
//! arriving or the session changing closes it. A Stop shows `Stopping…` until its task leaves the list, the host
//! refuses it, or `STOP_TASK_WAIT` passes.

use ccm_domain::SessionId;
use ccm_domain::backend::chat::ChatCommand;
use rune::Key;

use super::State;
use crate::chat::keys::Press;
use crate::chat::tasks::{Chip, Panel, chip};
use crate::tokens::chat::STOP_TASK_WAIT;

/// The open panel, for the session it opened on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TasksPanel {
    pub session: SessionId,
    pub panel: Panel,
}

/// `STOP_TASK_WAIT` in the backend clock's milliseconds.
fn wait_ms() -> i64 {
    i64::try_from(STOP_TASK_WAIT.as_millis()).unwrap_or(i64::MAX)
}

impl State {
    /// ⌥J and the chip: opens over the shown session's tasks with the box focused (the other dock menus close), or
    /// closes. With no task running there is nothing to open, and a waiting card owns the box's keys.
    pub fn toggle_tasks(&mut self) {
        if self.close_tasks() {
            return;
        }
        let (Some(session), Some(chat)) = (self.active.clone(), self.chat()) else { return };
        let tasks = chat.background_tasks();
        if tasks.is_empty() || chat.lock.head().is_some() {
            return;
        }
        let panel = Panel::open(tasks);
        self.chat.stop_seen = chat.stop_refused;
        self.chat.slash = None;
        self.chat.model = None;
        self.chat.stash = None;
        self.chat.draft.focused = true;
        self.chat.tasks = Some(TasksPanel { session, panel });
    }

    /// The activity row's chip for the shown session's tasks.
    pub fn task_chip(&self, narrow: bool) -> Option<Chip> {
        let chat = self.chat()?;
        chip(chat.background_tasks(), chat.busy(), narrow, self.shared.now_ms())
    }

    pub fn close_tasks(&mut self) -> bool {
        self.chat.tasks.take().is_some()
    }

    /// A key in the box while the panel is open: true when it was the panel's.
    pub(super) fn tasks_press(&mut self, p: &Press) -> bool {
        let m = p.ev.mods;
        let bare = !(m.shift || m.cmd || m.alt || m.ctrl || m.logo);
        match &p.ev.key {
            Key::Up | Key::Down if bare => {
                if let Some(open) = self.chat.tasks.as_mut() {
                    open.panel.step(p.ev.key == Key::Down);
                }
                true
            }
            Key::Backspace if (m.cmd || m.logo) && !m.ctrl && !m.alt && !m.shift => {
                if let Some(id) = self.chat.tasks.as_ref().and_then(|o| o.panel.active_stoppable()) {
                    self.stop_task(&id);
                }
                true
            }
            _ => false,
        }
    }

    /// A row's Stop: `Stopping…` until the task leaves the list.
    pub fn stop_task(&mut self, id: &str) {
        if !self.reaches_active() {
            return;
        }
        let now = self.shared.now_ms();
        let Some(open) = self.chat.tasks.as_mut() else { return };
        open.panel.stopping(id, now);
        self.send_chat(ChatCommand::StopTask { task: id.to_owned() });
    }

    /// The pointer moved onto a row: the keys act on it.
    pub fn hover_task(&mut self, id: &str) {
        if let Some(open) = self.chat.tasks.as_mut() {
            open.panel.hover(id);
        }
    }

    /// The fold moved: the panel follows the live list (or closes once the session is no longer shown), and a refused
    /// Stop gives every button back.
    pub(super) fn follow_tasks(&mut self) {
        let Some(open) = self.chat.tasks.as_ref() else { return };
        if self.active.as_ref() != Some(&open.session) {
            self.chat.tasks = None;
            return;
        }
        let now = self.shared.now_ms();
        let (live, refused) = self.chat().map_or((Vec::new(), 0), |c| (c.background_tasks().to_vec(), c.stop_refused));
        let seen = std::mem::replace(&mut self.chat.stop_seen, refused);
        if let Some(open) = self.chat.tasks.as_mut() {
            if refused > seen {
                open.panel.stops_refused();
            }
            open.panel.sync(&live, now);
        }
    }

    /// The panel's clocks and its waiting Stops, at `now_ms`: true when a Stop gave up; the soonest moment either
    /// changes what draws.
    pub(super) fn flush_tasks(&mut self, now_ms: i64) -> (bool, Option<i64>) {
        let Some(open) = self.chat.tasks.as_mut() else { return (false, None) };
        let expired = open.panel.expire(now_ms, wait_ms());
        let tick = open.panel.next_tick_ms(now_ms).map(|ms| now_ms + ms);
        let soonest = [tick, open.panel.stop_deadline(wait_ms())].into_iter().flatten().min();
        (expired, soonest)
    }
}
