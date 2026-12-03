//! The activity row: what the live turn is doing, from `system/status`, `thinking_tokens`, `api_retry`,
//! `background_tasks_changed` and the stream's blocks. One `ChatEvent::Activity` follows a line's events, only when the
//! row changed; deltas never change it.

use ccm_domain::backend::chat::{Activity, BlockKind, ChatEvent, RunState};
use serde_json::Value;

use crate::util::str_at;

#[derive(Default)]
pub(super) struct Tracker {
    shown: Activity,
    /// Backgrounded tasks still running (`background_tasks_changed`): they outlive the turn.
    background: u32,
    turn: bool,
}

impl Tracker {
    /// A `system` line's progress; any other subtype changes nothing.
    pub(super) fn system(&mut self, v: &Value, subtype: &str, now_ms: i64) {
        let mut next = self.shown.clone();
        let next = &mut next;
        match subtype {
            "status" => match str_at(v, "status") {
                Some("requesting") => {
                    self.turn = true;
                    set(next, Some("requesting".into()), now_ms);
                    next.retry = None;
                }
                Some("compacting") => set(next, Some("compacting".into()), now_ms),
                None if v.get("compact_result").is_some_and(|r| !r.is_null()) => set(next, None, now_ms),
                _ => return,
            },
            "thinking_tokens" => next.tokens = v.get("estimated_tokens").and_then(Value::as_u64),
            "api_retry" => {
                let n = |key| v.get(key).and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok());
                set(next, Some("retrying".into()), now_ms);
                next.retry = Some((n("attempt").unwrap_or(1), n("max_retries").unwrap_or(0)));
            }
            "background_tasks_changed" => {
                let count = v.get("tasks").and_then(Value::as_array).map_or(0, Vec::len);
                self.background = u32::try_from(count).unwrap_or(u32::MAX);
                if !self.turn {
                    let label = (self.background > 0).then(|| "background".to_string());
                    set(next, label, now_ms);
                }
            }
            _ => return,
        }
        self.shown = std::mem::take(next);
    }

    /// Folds a line's events.
    pub(super) fn events(&mut self, events: &[ChatEvent], now_ms: i64) {
        for event in events {
            let label = match event {
                ChatEvent::BlockStart { block: BlockKind::Thinking, .. } => Some("thinking".to_string()),
                ChatEvent::BlockStart { block: BlockKind::Text, .. } => Some("responding".to_string()),
                ChatEvent::BlockStart { block: BlockKind::ToolUse, tool_name, .. } => {
                    Some(format!("tool:{}", tool_name.as_deref().unwrap_or_default()))
                }
                ChatEvent::Run { run: RunState::Running } => {
                    self.turn = true;
                    continue;
                }
                ChatEvent::TurnEnded { .. } | ChatEvent::Run { run: RunState::Idle } => {
                    self.turn = false;
                    let label = (self.background > 0).then(|| "background".to_string());
                    let mut next = Activity { tokens: None, retry: None, ..self.shown.clone() };
                    set(&mut next, label, now_ms);
                    self.shown = next;
                    continue;
                }
                _ => continue,
            };
            let mut next = Activity { retry: None, ..self.shown.clone() };
            if !matches!(event, ChatEvent::BlockStart { block: BlockKind::Thinking, .. }) {
                next.tokens = None;
            }
            set(&mut next, label, now_ms);
            self.shown = next;
        }
    }

    pub(super) fn shown(&self) -> &Activity {
        &self.shown
    }
}

/// Shows `label`, its clock restarting only when the label changes.
fn set(activity: &mut Activity, label: Option<String>, now_ms: i64) {
    if activity.label != label {
        activity.since_ms = label.as_ref().map(|_| now_ms);
        activity.label = label;
    }
}
