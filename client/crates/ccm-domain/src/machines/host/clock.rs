//! The host's half of the activity row: when the running turn began, how the last one ended, whether Agy's detached
//! work runs and which tasks run in the background, folded from the host's own events. The driver names the step; the
//! host stamps every `Activity` with this, so a snapshot replays the row a live window drew.

use crate::backend::chat::{Activity, BackgroundTask, ChatEvent, PromptStage, RunState, TurnEnd, TurnOutcome};

/// The label a driver gives work that outlives its turn.
pub const BACKGROUND: &str = "background";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnClock {
    since: Option<i64>,
    ended: Option<TurnEnd>,
    detached: bool,
    tasks: Vec<BackgroundTask>,
}

impl TurnClock {
    pub fn new() -> TurnClock {
        TurnClock::default()
    }

    /// Folds one host event seen at `now_ms`; true when the row it stamps changed.
    pub fn event(&mut self, event: &ChatEvent, now_ms: i64) -> bool {
        let before = self.clone();
        match event {
            ChatEvent::Run { run: RunState::Running } | ChatEvent::Prompt { stage: PromptStage::Started, .. } => self.begin(now_ms),
            // A request with no prompt (a background task's own turn) begins one too.
            ChatEvent::Activity { activity } if activity.label.as_deref() == Some("requesting") => self.begin(now_ms),
            // An idle with no turn end (a host that went quiet) leaves no end line.
            ChatEvent::Run { run: RunState::Idle } => self.since = None,
            ChatEvent::TurnEnded { ok, interrupted, local, .. } => {
                if let Some(since) = self.since.take()
                    && !local
                {
                    let outcome = match (*interrupted, *ok) {
                        (true, _) => TurnOutcome::Stopped,
                        (false, false) => TurnOutcome::Failed,
                        (false, true) => TurnOutcome::Done,
                    };
                    self.ended = Some(TurnEnd { outcome, took_ms: now_ms.saturating_sub(since).max(0) });
                }
            }
            ChatEvent::Detached { active } => self.detached = *active,
            ChatEvent::BackgroundTasks { tasks } => self.tasks.clone_from(tasks),
            ChatEvent::Exit { .. } => *self = TurnClock::default(),
            _ => {}
        }
        *self != before
    }

    /// Idempotent per turn: the first sign of a turn starts its clock and clears the last turn's end.
    fn begin(&mut self, now_ms: i64) {
        if self.since.is_none() {
            self.since = Some(now_ms);
            self.ended = None;
        }
    }

    /// When the running turn began.
    pub fn since(&self) -> Option<i64> {
        self.since
    }

    /// How the last turn ended, while no other runs.
    pub fn ended(&self) -> Option<TurnEnd> {
        self.since.map_or(self.ended, |_| None)
    }

    /// `activity` (the driver's step) as the row shows it: with the turn's clock and end, the background tasks, and
    /// detached work counted among them.
    pub fn stamp(&self, activity: Activity) -> Activity {
        let listed = u32::try_from(self.tasks.len()).unwrap_or(u32::MAX);
        let background = activity.background.max(listed).max(u32::from(self.detached));
        Activity { turn_since_ms: self.since, ended: self.ended(), background, background_tasks: self.tasks.clone(), ..activity }
    }
}

/// `activity` once its turn ended: no step is shown but work running in the background.
pub fn between_turns(activity: &Activity) -> Activity {
    let background = activity.label.as_deref() == Some(BACKGROUND);
    let label = background.then(|| BACKGROUND.to_owned());
    let since_ms = if background { activity.since_ms } else { None };
    Activity {
        label,
        since_ms,
        background: activity.background,
        background_tasks: activity.background_tasks.clone(),
        ..Activity::default()
    }
}
