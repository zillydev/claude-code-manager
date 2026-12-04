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
                    no_retry(next);
                }
                Some("compacting") => set(next, Some("compacting".into()), now_ms),
                None if v.get("compact_result").is_some_and(|r| !r.is_null()) => set(next, None, now_ms),
                _ => return,
            },
            "thinking_tokens" => next.tokens = v.get("estimated_tokens").and_then(Value::as_u64),
            "api_retry" => {
                let n = |key| v.get(key).and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok());
                // A second attempt restarts the step's clock.
                next.label = None;
                set(next, Some("retrying".into()), now_ms);
                next.retry = Some((n("attempt").unwrap_or(1), n("max_retries").unwrap_or(0)));
                next.retry_cause = Some(retry_cause(v.get("error_status").and_then(Value::as_u64)).to_owned());
                let delay = v.get("retry_delay_ms").and_then(Value::as_i64).unwrap_or(0);
                next.retry_at_ms = Some(now_ms.saturating_add(delay));
            }
            "background_tasks_changed" => {
                let count = v.get("tasks").and_then(Value::as_array).map_or(0, Vec::len);
                self.background = u32::try_from(count).unwrap_or(u32::MAX);
                next.background = self.background;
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
                    let mut next = Activity { tokens: None, ..self.shown.clone() };
                    no_retry(&mut next);
                    set(&mut next, label, now_ms);
                    self.shown = next;
                    continue;
                }
                _ => continue,
            };
            let mut next = self.shown.clone();
            no_retry(&mut next);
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

/// Why an `api_retry` retries, by the status that failed (Tauri's `RetryCause::from_status`).
fn retry_cause(status: Option<u64>) -> &'static str {
    match status {
        None => "unreachable",
        Some(429) => "rate_limited",
        Some(s) if s >= 500 => "server",
        Some(_) => "other",
    }
}

fn no_retry(activity: &mut Activity) {
    (activity.retry, activity.retry_cause, activity.retry_at_ms) = (None, None, None);
}

/// Shows `label`, its clock restarting only when the label changes.
fn set(activity: &mut Activity, label: Option<String>, now_ms: i64) {
    if activity.label != label {
        activity.since_ms = label.as_ref().map(|_| now_ms);
        activity.label = label;
    }
}
