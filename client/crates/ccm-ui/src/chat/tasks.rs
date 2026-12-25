//! The dock's background tasks (`Activity.background_tasks`): the chip at the activity row's right end, and the panel
//! over it (⌥J), newest first so it grows upward without moving a row, a task that ends kept dimmed in its place until
//! the panel closes so a Stop never lands on the row that slid under the pointer.

use std::collections::BTreeMap;

use ccm_domain::backend::chat::{BackgroundTask, BackgroundTaskKind, BackgroundTaskRelation};

use super::activity::{format_duration, since_tick_ms};

/// The panel's title over its rows.
pub fn title(live: usize) -> String {
    format!("Running in the background ({live})")
}

/// The panel's foot: its keys, Stop's only where a row can stop.
pub fn foot(stoppable: bool) -> &'static str {
    if stoppable { "⌥J to toggle · ↑↓ select · ⌘⌫ stop" } else { "⌥J to toggle · ↑↓ select" }
}

/// The chip's mark before its label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipMark {
    /// The one task's kind.
    Kind(BackgroundTaskKind),
    /// The working tone's dot mid-turn, the warning tone's between turns.
    Working,
    Still,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chip {
    pub mark: ChipMark,
    pub label: String,
    pub tooltip: String,
    /// When its clock next shows another figure.
    pub since: Option<i64>,
}

/// The chip for `tasks`: one between turns names itself and its clock, else a count (a narrow pane's bare).
pub fn chip(tasks: &[BackgroundTask], turn: bool, narrow: bool, now_ms: i64) -> Option<Chip> {
    let n = tasks.len();
    let tooltip = format!("{} in the background (⌥J)", if n == 1 { "1 task".to_owned() } else { format!("{n} tasks") });
    match tasks {
        [] => None,
        [one] if !turn && !narrow => {
            let label = match one.started_at_ms {
                Some(from) => format!("{} · {}", one.title, format_duration(now_ms - from)),
                None => one.title.clone(),
            };
            Some(Chip { mark: ChipMark::Kind(one.kind), label, tooltip, since: one.started_at_ms })
        }
        _ => {
            let label = if narrow { n.to_string() } else { format!("{n} running") };
            Some(Chip { mark: if turn { ChipMark::Working } else { ChipMark::Still }, label, tooltip, since: None })
        }
    }
}

/// The activity row's phrase while an open turn waits on its background work and streams nothing: `Waiting on X`.
pub fn waiting_phrase(tasks: &[BackgroundTask]) -> Option<String> {
    let waiting: Vec<&BackgroundTask> = tasks.iter().filter(|t| t.relation == BackgroundTaskRelation::Waiting).collect();
    match waiting.as_slice() {
        [] => None,
        [one] => Some(format!("Waiting on {}", one.title)),
        many => Some(format!("Waiting on {} tasks", many.len())),
    }
}

/// How a row's task ended while the panel was open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Done,
    Stopped,
}

/// The tag beside a row's title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    Waiting,
    Daemon,
    Done,
    Stopped,
}

impl Badge {
    pub fn says(self) -> &'static str {
        match self {
            Badge::Waiting => "waiting",
            Badge::Daemon => "daemon",
            Badge::Done => "done",
            Badge::Stopped => "stopped",
        }
    }
}

/// A row's Stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The CLI stops only its whole tree (Agy), or the task ended.
    None,
    Ready,
    /// Asked; waits for the task to leave the list.
    Stopping,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub kind: BackgroundTaskKind,
    pub title: String,
    pub detail: Option<String>,
    /// The detail is a command, drawn in mono.
    pub command: bool,
    pub badge: Option<Badge>,
    pub elapsed: Option<String>,
    pub stop: Stop,
    pub ended: bool,
    pub active: bool,
}

/// The open panel: every task shown since it opened, newest first, and what became of each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Panel {
    rows: Vec<BackgroundTask>,
    ended: BTreeMap<String, (Ended, i64)>,
    /// Stops asked, by task, each with when.
    stopping: BTreeMap<String, i64>,
    active: Option<String>,
}

impl Panel {
    /// Opens over `live` (oldest first), its newest row highlighted.
    pub fn open(live: &[BackgroundTask]) -> Panel {
        let rows: Vec<BackgroundTask> = live.iter().rev().cloned().collect();
        let active = rows.first().map(|t| t.id.clone());
        Panel { rows, ended: BTreeMap::new(), stopping: BTreeMap::new(), active }
    }

    /// The live list changed at `now_ms`: a new task goes on top, a listed one takes what is known of it now, and one
    /// that left stays where it was, ended (stopped if a Stop asked for it).
    pub fn sync(&mut self, live: &[BackgroundTask], now_ms: i64) {
        for task in live {
            match self.rows.iter_mut().find(|r| r.id == task.id) {
                Some(row) => row.clone_from(task),
                None => self.rows.insert(0, task.clone()),
            }
            self.ended.remove(&task.id);
        }
        for row in &self.rows {
            if !live.iter().any(|t| t.id == row.id) && !self.ended.contains_key(&row.id) {
                let how = if self.stopping.remove(&row.id).is_some() { Ended::Stopped } else { Ended::Done };
                self.ended.insert(row.id.clone(), (how, now_ms));
            }
        }
        if self.active.as_ref().is_none_or(|a| !self.rows.iter().any(|r| r.id == *a)) {
            self.active = self.rows.first().map(|t| t.id.clone());
        }
    }

    pub fn stopping(&mut self, id: &str, now_ms: i64) {
        self.stopping.insert(id.to_owned(), now_ms);
    }

    /// The CLI refused a Stop: every button comes back.
    pub fn stops_refused(&mut self) {
        self.stopping.clear();
    }

    /// A Stop older than `wait_ms` gives its button back; true when one did.
    pub fn expire(&mut self, now_ms: i64, wait_ms: i64) -> bool {
        let before = self.stopping.len();
        self.stopping.retain(|_, at| now_ms - *at < wait_ms);
        self.stopping.len() != before
    }

    /// When the oldest waiting Stop gives up.
    pub fn stop_deadline(&self, wait_ms: i64) -> Option<i64> {
        self.stopping.values().min().map(|at| at + wait_ms)
    }

    /// Moves the highlight `down` or up, staying at the ends.
    pub fn step(&mut self, down: bool) {
        let at = self.active.as_ref().and_then(|a| self.rows.iter().position(|r| r.id == *a));
        let next = match (at, down) {
            (None, _) => 0,
            (Some(i), true) => (i + 1).min(self.rows.len().saturating_sub(1)),
            (Some(i), false) => i.saturating_sub(1),
        };
        self.active = self.rows.get(next).map(|t| t.id.clone());
    }

    /// The highlighted task's id.
    pub fn active(&self) -> Option<&str> {
        self.active.as_deref()
    }

    pub fn hover(&mut self, id: &str) {
        self.active = Some(id.to_owned());
    }

    /// The highlighted task, when it can stop now.
    pub fn active_stoppable(&self) -> Option<String> {
        let id = self.active.as_ref()?;
        let row = self.rows.iter().find(|r| r.id == *id)?;
        (row.can_stop && !self.ended.contains_key(id) && !self.stopping.contains_key(id)).then(|| id.clone())
    }

    /// How many rows still run.
    pub fn live(&self) -> usize {
        self.rows.iter().filter(|r| !self.ended.contains_key(&r.id)).count()
    }

    pub fn any_stoppable(&self) -> bool {
        self.rows.iter().any(|r| r.can_stop)
    }

    /// The rows as drawn at `now_ms`.
    pub fn rows(&self, now_ms: i64) -> Vec<Row> {
        self.rows
            .iter()
            .map(|t| {
                let ended = self.ended.get(&t.id).copied();
                let until = ended.map_or(now_ms, |(_, at)| at);
                let badge = match (ended, t.relation) {
                    (Some((Ended::Done, _)), _) => Some(Badge::Done),
                    (Some((Ended::Stopped, _)), _) => Some(Badge::Stopped),
                    (None, BackgroundTaskRelation::Waiting) => Some(Badge::Waiting),
                    (None, BackgroundTaskRelation::Daemon) => Some(Badge::Daemon),
                    (None, BackgroundTaskRelation::Running) => None,
                };
                let stop = match (ended, t.can_stop) {
                    (None, true) if self.stopping.contains_key(&t.id) => Stop::Stopping,
                    (None, true) => Stop::Ready,
                    _ => Stop::None,
                };
                Row {
                    id: t.id.clone(),
                    kind: t.kind,
                    title: t.title.clone(),
                    detail: t.detail.clone(),
                    command: t.kind == BackgroundTaskKind::Shell,
                    badge,
                    elapsed: t.started_at_ms.map(|from| format_duration(until - from)),
                    stop,
                    ended: ended.is_some(),
                    active: self.active.as_deref() == Some(t.id.as_str()),
                }
            })
            .collect()
    }

    /// How long until a running row's clock shows another figure.
    pub fn next_tick_ms(&self, now_ms: i64) -> Option<i64> {
        let running = self.rows.iter().filter(|r| !self.ended.contains_key(&r.id));
        running.filter_map(|r| r.started_at_ms).map(|from| since_tick_ms(from, now_ms)).min()
    }
}

#[cfg(test)]
mod tests;
