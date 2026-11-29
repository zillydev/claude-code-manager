//! What Claude is doing in a chat-hosted session's turn, folded from its events and the translator's progress
//! signals into one [`Activity`] the activity row draws.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use super::protocol::Signal;
use super::{BlockKind, ChatEvent, QueueState, RunState};

/// What the row draws. Serialized camelCase; times are epoch milliseconds by the host's clock.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    /// None between turns.
    pub step: Option<Step>,
    pub turn_since: Option<i64>,
    pub step_since: Option<i64>,
    /// The last turn's end, until the next turn begins.
    pub end: Option<TurnEnd>,
    /// Tasks Claude runs in the background.
    pub background: u32,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Step {
    Working,
    Thinking { tokens: Option<u64> },
    Writing,
    Preparing { tool: String },
    /// The running calls' names, oldest first.
    Running { tools: Vec<String> },
    Waiting,
    Compacting,
    Retrying { attempt: u32, max: u32, delay_ms: u64, cause: RetryCause },
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum RetryCause {
    /// 5xx, 529 included.
    Server,
    /// 429.
    RateLimited,
    /// No status: the request never got an answer.
    Unreachable,
    Other,
}

impl RetryCause {
    /// From `system/api_retry`'s `error_status`.
    pub fn from_status(status: Option<u16>) -> Self {
        match status {
            None => RetryCause::Unreachable,
            Some(429) => RetryCause::RateLimited,
            Some(s) if s >= 500 => RetryCause::Server,
            Some(_) => RetryCause::Other,
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TurnEnd {
    pub outcome: Outcome,
    pub duration_ms: u64,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Done,
    Stopped,
    Failed,
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// A tool call whose block has stopped and whose result has not arrived.
#[derive(Debug)]
struct Call {
    id: String,
    name: String,
    since: i64,
}

#[derive(Debug)]
struct Retry {
    attempt: u32,
    max: u32,
    delay_ms: u64,
    cause: RetryCause,
}

/// Folds a host's events and the translator's progress signals; `observe` and `signal` return the new `Activity`
/// when it changed, else None.
#[derive(Default, Debug)]
pub struct Tracker {
    activity: Activity,
    turn_begun: bool,
    /// The streaming block: its index and the step it reads as.
    open: Option<(u32, Step)>,
    /// The current message's tool_use blocks by index: their id and name.
    tools: HashMap<u32, (String, String)>,
    /// Oldest first.
    running: Vec<Call>,
    waiting: bool,
    compacting: bool,
    retry: Option<Retry>,
    stats: Option<(u64, bool)>,
    background: u32,
}

impl Tracker {
    pub fn observe(&mut self, ev: &ChatEvent, now_ms: i64) -> Option<Activity> {
        match ev {
            ChatEvent::State { state: RunState::Running } => {
                if self.waiting {
                    self.waiting = false;
                    // A permission holds its call until it is answered.
                    self.running.iter_mut().for_each(|c| c.since = now_ms);
                }
                self.begin_turn(now_ms);
            }
            ChatEvent::State { state: RunState::RequiresAction } => self.waiting = true,
            ChatEvent::State { state: RunState::Idle } => {
                self.waiting = false;
                if self.turn_begun {
                    self.clear_turn();
                }
            }
            ChatEvent::Queue { state: QueueState::Started, .. } => self.begin_turn(now_ms),
            ChatEvent::StreamStart { .. } => {
                self.retry = None;
                self.open = None;
                self.tools.clear();
            }
            ChatEvent::BlockStart { index, block, .. } => {
                let step = match block {
                    BlockKind::Thinking => Step::Thinking { tokens: None },
                    BlockKind::Text => Step::Writing,
                    BlockKind::ToolUse { id, name } => {
                        self.tools.insert(*index, (id.clone(), name.clone()));
                        Step::Preparing { tool: name.clone() }
                    }
                };
                self.open = Some((*index, step));
            }
            ChatEvent::BlockStop { index } => {
                if self.open.as_ref().is_some_and(|(i, _)| i == index) {
                    self.open = None;
                }
                if let Some((id, name)) = self.tools.remove(index) {
                    self.running.push(Call { id, name, since: now_ms });
                }
            }
            ChatEvent::Result { ok, local, .. } => {
                let stats = self.stats.take();
                if !*local {
                    let (duration_ms, interrupted) = stats.unwrap_or_else(|| {
                        let since = self.activity.turn_since.unwrap_or(now_ms);
                        ((now_ms - since).max(0) as u64, false)
                    });
                    let outcome = match (interrupted, ok) {
                        (true, _) => Outcome::Stopped,
                        (false, false) => Outcome::Failed,
                        (false, true) => Outcome::Done,
                    };
                    self.activity.end = Some(TurnEnd { outcome, duration_ms });
                }
                self.clear_turn();
            }
            ChatEvent::Exit { .. } => {
                let changed = self.activity != Activity::default();
                *self = Tracker::default();
                return changed.then(Activity::default);
            }
            ChatEvent::TextDelta { .. }
            | ChatEvent::ThinkingDelta { .. }
            | ChatEvent::ToolInputDelta { .. }
            | ChatEvent::Message { .. }
            | ChatEvent::Question { .. }
            | ChatEvent::Permission { .. }
            | ChatEvent::RequestCancelled { .. }
            | ChatEvent::Activity { .. }
            | ChatEvent::ApiError(_)
            | ChatEvent::CommandOutput { .. }
            | ChatEvent::Queue { .. } => return None,
        }
        self.derive(now_ms)
    }

    pub fn signal(&mut self, s: &Signal, now_ms: i64) -> Option<Activity> {
        match s {
            Signal::Requesting => {
                self.retry = None;
                self.begin_turn(now_ms);
            }
            Signal::Compacting => self.compacting = true,
            Signal::Compacted => self.compacting = false,
            Signal::ThinkingTokens(n) => {
                if let Some((_, Step::Thinking { tokens })) = &mut self.open {
                    *tokens = Some(*n);
                }
            }
            Signal::Retry { attempt, max, delay_ms, status, .. } => {
                self.retry = Some(Retry { attempt: *attempt, max: *max, delay_ms: *delay_ms, cause: RetryCause::from_status(*status) });
            }
            Signal::ToolDone { tool_use_id } => self.running.retain(|c| &c.id != tool_use_id),
            Signal::TurnStats { duration_ms, interrupted } => self.stats = Some((*duration_ms, *interrupted)),
            Signal::Background { count } => self.background = *count,
        }
        self.derive(now_ms)
    }

    pub fn activity(&self) -> &Activity {
        &self.activity
    }

    fn begin_turn(&mut self, now_ms: i64) {
        if self.turn_begun {
            return;
        }
        self.turn_begun = true;
        self.activity.turn_since = Some(now_ms);
        self.activity.end = None;
    }

    /// Everything of the turn but its end and the background count.
    fn clear_turn(&mut self) {
        let Tracker { activity, background, .. } = std::mem::take(self);
        *self = Tracker { activity: Activity { turn_since: None, ..activity }, background, ..Tracker::default() };
    }

    /// Recomputes the step from the kept facts; returns the activity when it changed.
    fn derive(&mut self, now_ms: i64) -> Option<Activity> {
        let step = if self.waiting {
            Some(Step::Waiting)
        } else if let Some(r) = &self.retry {
            Some(Step::Retrying { attempt: r.attempt, max: r.max, delay_ms: r.delay_ms, cause: r.cause })
        } else if self.compacting {
            Some(Step::Compacting)
        } else if !self.running.is_empty() {
            Some(Step::Running { tools: self.running.iter().map(|c| c.name.clone()).collect() })
        } else if let Some((_, step)) = &self.open {
            Some(step.clone())
        } else if self.turn_begun {
            Some(Step::Working)
        } else {
            None
        };
        let step_since = match &step {
            None => None,
            Some(Step::Running { .. }) => self.running.iter().map(|c| c.since).min(),
            Some(s) => match (&self.activity.step, self.activity.step_since) {
                (Some(prev), Some(since)) if same_step(prev, s) => Some(since),
                _ => Some(now_ms),
            },
        };
        let next = Activity { step, step_since, background: self.background, ..self.activity.clone() };
        if next == self.activity {
            return None;
        }
        self.activity = next;
        Some(self.activity.clone())
    }
}

/// Whether `b` continues `a`: a thinking estimate alone does not start a new step.
fn same_step(a: &Step, b: &Step) -> bool {
    matches!((a, b), (Step::Thinking { .. }, Step::Thinking { .. })) || a == b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running() -> ChatEvent {
        ChatEvent::State { state: RunState::Running }
    }
    fn idle() -> ChatEvent {
        ChatEvent::State { state: RunState::Idle }
    }
    fn asking() -> ChatEvent {
        ChatEvent::State { state: RunState::RequiresAction }
    }
    fn stream() -> ChatEvent {
        ChatEvent::StreamStart { message_id: "m".into(), model: None, prompts: vec![] }
    }
    fn start(index: u32, block: BlockKind) -> ChatEvent {
        ChatEvent::BlockStart { index, block, effort: None }
    }
    fn tool(id: &str, name: &str) -> BlockKind {
        BlockKind::ToolUse { id: id.into(), name: name.into() }
    }
    fn stop(index: u32) -> ChatEvent {
        ChatEvent::BlockStop { index }
    }
    fn done(id: &str) -> Signal {
        Signal::ToolDone { tool_use_id: id.into() }
    }
    fn result(ok: bool) -> ChatEvent {
        ChatEvent::Result { ok, subtype: "success".into(), text: None, local: false, interrupted: false }
    }
    fn stats(duration_ms: u64, interrupted: bool) -> Signal {
        Signal::TurnStats { duration_ms, interrupted }
    }
    fn running_tools(tools: &[&str]) -> Step {
        Step::Running { tools: tools.iter().map(|t| t.to_string()).collect() }
    }

    /// Feeds signals and events at their times, keeping the step after each input that sent an `Activity`.
    #[allow(clippy::large_enum_variant)]
    enum In {
        E(ChatEvent),
        S(Signal),
    }
    fn fold(t: &mut Tracker, inputs: Vec<(i64, In)>) -> Vec<Option<Step>> {
        let mut steps = vec![];
        for (now, input) in inputs {
            let sent = match input {
                In::E(e) => t.observe(&e, now),
                In::S(s) => t.signal(&s, now),
            };
            if let Some(a) = sent {
                assert_eq!(&a, t.activity(), "the sent activity is the tracker's");
                steps.push(a.step);
            }
        }
        steps
    }
    use In::{E, S};

    #[test]
    fn retry_causes_follow_the_status() {
        assert_eq!(RetryCause::from_status(Some(529)), RetryCause::Server);
        assert_eq!(RetryCause::from_status(Some(500)), RetryCause::Server);
        assert_eq!(RetryCause::from_status(Some(429)), RetryCause::RateLimited);
        assert_eq!(RetryCause::from_status(None), RetryCause::Unreachable);
        assert_eq!(RetryCause::from_status(Some(400)), RetryCause::Other);
    }

    #[test]
    fn serializes_as_the_page_reads_it() {
        let a = Activity {
            step: Some(Step::Retrying { attempt: 2, max: 10, delay_ms: 1033, cause: RetryCause::RateLimited }),
            turn_since: Some(5),
            step_since: Some(7),
            end: Some(TurnEnd { outcome: Outcome::Stopped, duration_ms: 12 }),
            background: 1,
        };
        assert_eq!(
            serde_json::to_value(&a).unwrap(),
            serde_json::json!({
                "step": { "kind": "retrying", "attempt": 2, "max": 10, "delay_ms": 1033, "cause": "rate_limited" },
                "turnSince": 5, "stepSince": 7,
                "end": { "outcome": "stopped", "durationMs": 12 },
                "background": 1,
            })
        );
        let thinking = serde_json::to_value(Step::Thinking { tokens: None }).unwrap();
        assert_eq!(thinking, serde_json::json!({ "kind": "thinking", "tokens": null }));
    }

    /// `activity-turn`'s first turn, as the translator gives it: two retries, thinking, a Bash call, thinking with
    /// estimates, text, the result.
    #[test]
    fn a_turn_names_each_step_with_its_clocks() {
        let mut t = Tracker::default();
        let retry = |attempt, delay_ms| Signal::Retry { attempt, max: 10, delay_ms, status: Some(529), error: Some("overloaded".into()) };
        let steps = fold(
            &mut t,
            vec![
                (134, E(running())),
                (135, E(ChatEvent::Queue { uuid: "p".into(), state: QueueState::Started })),
                (162, S(Signal::Requesting)),
                (455, S(retry(1, 555))),
                (1023, S(retry(2, 1033))),
                (3420, E(stream())),
                (3420, E(start(0, BlockKind::Thinking))),
                (3500, E(ChatEvent::ThinkingDelta { index: 0, text: "hm".into() })),
                (3602, E(stop(0))),
                (3602, E(start(1, tool("t1", "Bash")))),
                (3700, E(ChatEvent::ToolInputDelta { index: 1, partial_json: "{".into() })),
                (3813, E(stop(1))),
                (21869, S(done("t1"))),
                (21875, S(Signal::Requesting)),
                (22849, E(stream())),
                (22992, E(start(0, BlockKind::Thinking))),
                (23245, S(Signal::ThinkingTokens(50))),
                (23639, S(Signal::ThinkingTokens(294))),
                (23639, E(stop(0))),
                (23639, E(start(1, BlockKind::Text))),
                (23700, E(ChatEvent::TextDelta { index: 1, text: "Yes".into() })),
                (23793, E(stop(1))),
                (23799, S(stats(23662, false))),
                (23799, E(result(true))),
                (23801, E(idle())),
            ],
        );
        let server = |attempt, delay_ms| Step::Retrying { attempt, max: 10, delay_ms, cause: RetryCause::Server };
        assert_eq!(
            steps,
            vec![
                Some(Step::Working),
                Some(server(1, 555)),
                Some(server(2, 1033)),
                Some(Step::Working),
                Some(Step::Thinking { tokens: None }),
                Some(Step::Working),
                Some(Step::Preparing { tool: "Bash".into() }),
                Some(running_tools(&["Bash"])),
                Some(Step::Working),
                Some(Step::Thinking { tokens: None }),
                Some(Step::Thinking { tokens: Some(50) }),
                Some(Step::Thinking { tokens: Some(294) }),
                Some(Step::Working),
                Some(Step::Writing),
                Some(Step::Working),
                None,
            ]
        );
        assert_eq!(t.activity().end, Some(TurnEnd { outcome: Outcome::Done, duration_ms: 23662 }));
        assert_eq!(t.activity().turn_since, None);
        assert_eq!(t.activity().step_since, None);
    }

    #[test]
    fn the_clocks_start_where_the_turn_and_the_step_begin() {
        let mut t = Tracker::default();
        t.observe(&running(), 100);
        assert_eq!((t.activity().turn_since, t.activity().step_since), (Some(100), Some(100)));
        t.signal(&Signal::Requesting, 150);
        assert_eq!(t.activity().step_since, Some(100), "Working stays Working");
        t.observe(&stream(), 200);
        t.observe(&start(0, BlockKind::Thinking), 300);
        assert_eq!(t.activity().step_since, Some(300));
        t.signal(&Signal::ThinkingTokens(50), 400);
        assert_eq!(t.activity().step_since, Some(300), "an estimate alone keeps the step's time");
        t.observe(&stop(0), 500);
        t.observe(&start(1, tool("a", "Bash")), 500);
        t.observe(&stop(1), 600);
        assert_eq!(t.activity().step, Some(running_tools(&["Bash"])));
        assert_eq!(t.activity().step_since, Some(600));
        assert_eq!(t.activity().turn_since, Some(100));
    }

    #[test]
    fn a_delta_sends_nothing() {
        let mut t = Tracker::default();
        t.observe(&running(), 1);
        t.observe(&stream(), 2);
        t.observe(&start(0, BlockKind::Text), 3);
        assert_eq!(t.observe(&ChatEvent::TextDelta { index: 0, text: "x".into() }, 4), None);
        assert_eq!(t.observe(&ChatEvent::Message { uuid: "u".into(), message_id: "m".into() }, 5), None);
        assert_eq!(t.signal(&Signal::Requesting, 6), None, "a request mid-turn while writing changes nothing");
    }

    /// `tools-parallel`: each Read's result arrives before the next block stops.
    #[test]
    fn calls_that_do_not_overlap_read_one_at_a_time() {
        let mut t = Tracker::default();
        let mut inputs = vec![(0, E(running())), (1, E(stream()))];
        for (i, id) in ["r1", "r2", "r3"].into_iter().enumerate() {
            let at = 10 * (i as i64 + 1);
            inputs.push((at, E(start(i as u32, tool(id, "Read")))));
            inputs.push((at + 1, E(stop(i as u32))));
            inputs.push((at + 2, S(done(id))));
        }
        let steps = fold(&mut t, inputs);
        let preparing = Some(Step::Preparing { tool: "Read".into() });
        let read = Some(running_tools(&["Read"]));
        let working = Some(Step::Working);
        assert_eq!(
            steps,
            vec![
                working.clone(),
                preparing.clone(),
                read.clone(),
                working.clone(),
                preparing.clone(),
                read.clone(),
                working.clone(),
                preparing,
                read,
                working,
            ]
        );
    }

    #[test]
    fn calls_that_overlap_read_together_from_the_oldest() {
        let mut t = Tracker::default();
        let steps = fold(
            &mut t,
            vec![
                (0, E(running())),
                (1, E(stream())),
                (10, E(start(0, tool("a", "Read")))),
                (20, E(stop(0))),
                (30, E(start(1, tool("b", "Read")))),
                (40, E(stop(1))),
            ],
        );
        assert_eq!(steps.last().unwrap(), &Some(running_tools(&["Read", "Read"])));
        assert_eq!(t.activity().step_since, Some(20));
        t.observe(&start(2, tool("c", "Bash")), 50);
        assert_eq!(t.activity().step, Some(running_tools(&["Read", "Read"])), "a running call outranks a block");
        t.signal(&done("a"), 60);
        assert_eq!(t.activity().step, Some(running_tools(&["Read"])));
        assert_eq!(t.activity().step_since, Some(40));
        t.signal(&done("b"), 70);
        assert_eq!(t.activity().step, Some(Step::Preparing { tool: "Bash".into() }));
        assert_eq!(t.activity().step_since, Some(70));
    }

    /// `perm-bash`: the call waits on the answer, then runs from it.
    #[test]
    fn a_permission_waits_then_runs_from_the_answer() {
        let mut t = Tracker::default();
        let steps = fold(
            &mut t,
            vec![
                (0, E(running())),
                (1, E(stream())),
                (1000, E(start(0, tool("b", "Bash")))),
                (1589, E(stop(0))),
                (1592, E(asking())),
                (5000, E(running())),
                (5033, S(done("b"))),
            ],
        );
        assert_eq!(
            steps,
            vec![
                Some(Step::Working),
                Some(Step::Preparing { tool: "Bash".into() }),
                Some(running_tools(&["Bash"])),
                Some(Step::Waiting),
                Some(running_tools(&["Bash"])),
                Some(Step::Working),
            ]
        );
        t.observe(&asking(), 6000);
        t.observe(&running(), 7000);
        assert_eq!(t.activity().turn_since, Some(0), "an answer does not begin a turn");
    }

    #[test]
    fn a_running_call_counts_from_the_answer() {
        let mut t = Tracker::default();
        t.observe(&running(), 0);
        t.observe(&stream(), 1);
        t.observe(&start(0, tool("b", "Bash")), 2);
        t.observe(&stop(0), 1589);
        t.observe(&asking(), 1592);
        assert_eq!(t.activity().step_since, Some(1592));
        t.observe(&running(), 5000);
        assert_eq!(t.activity().step_since, Some(5000));
    }

    #[test]
    fn a_retry_clears_when_the_reply_starts_or_a_request_goes_out() {
        let mut t = Tracker::default();
        let retry = Signal::Retry { attempt: 1, max: 10, delay_ms: 555, status: None, error: None };
        t.observe(&running(), 0);
        t.signal(&retry, 10);
        assert_eq!(
            t.activity().step,
            Some(Step::Retrying { attempt: 1, max: 10, delay_ms: 555, cause: RetryCause::Unreachable })
        );
        assert_eq!(t.activity().step_since, Some(10));
        t.observe(&stream(), 600);
        assert_eq!(t.activity().step, Some(Step::Working));
        t.signal(&retry, 700);
        t.signal(&Signal::Requesting, 800);
        assert_eq!(t.activity().step, Some(Step::Working));
    }

    #[test]
    fn a_second_attempt_restarts_the_step() {
        let mut t = Tracker::default();
        let retry = |attempt| Signal::Retry { attempt, max: 10, delay_ms: 1000, status: Some(529), error: None };
        t.observe(&running(), 0);
        t.signal(&retry(1), 10);
        t.signal(&retry(2), 1020);
        assert_eq!(t.activity().step_since, Some(1020));
    }

    #[test]
    fn compaction_shows_while_it_runs() {
        let mut t = Tracker::default();
        let steps = fold(
            &mut t,
            vec![
                (0, E(running())),
                (5, S(Signal::Compacting)),
                (8800, S(Signal::Compacted)),
                (8810, E(ChatEvent::Result { ok: true, subtype: "success".into(), text: Some("Compacted".into()), local: true, interrupted: false })),
            ],
        );
        assert_eq!(steps, vec![Some(Step::Working), Some(Step::Compacting), Some(Step::Working), None]);
        assert_eq!(t.activity().end, None, "a local command leaves no end line");
    }

    #[test]
    fn the_end_says_stopped_failed_or_done() {
        let end = |stats_in: Option<Signal>, ok: bool| {
            let mut t = Tracker::default();
            t.observe(&running(), 1000);
            if let Some(s) = stats_in {
                t.signal(&s, 4000);
            }
            t.observe(&result(ok), 4000);
            t.activity().end.clone()
        };
        assert_eq!(end(Some(stats(3000, true)), false), Some(TurnEnd { outcome: Outcome::Stopped, duration_ms: 3000 }));
        assert_eq!(end(Some(stats(3000, false)), false), Some(TurnEnd { outcome: Outcome::Failed, duration_ms: 3000 }));
        assert_eq!(end(Some(stats(2500, false)), true), Some(TurnEnd { outcome: Outcome::Done, duration_ms: 2500 }));
        assert_eq!(
            end(None, true),
            Some(TurnEnd { outcome: Outcome::Done, duration_ms: 3000 }),
            "a result with no figures counts from the turn's start"
        );
    }

    #[test]
    fn the_next_turn_clears_the_end() {
        let mut t = Tracker::default();
        t.observe(&running(), 0);
        t.signal(&stats(10, false), 10);
        t.observe(&result(true), 10);
        t.observe(&idle(), 11);
        assert!(t.activity().end.is_some());
        assert_eq!(t.observe(&running(), 50).and_then(|a| a.end), None);
        assert_eq!(t.activity().turn_since, Some(50));
    }

    /// `interrupt-queued`: the queued prompt starts with no idle between the result and it.
    #[test]
    fn a_queued_prompt_starting_after_a_result_begins_a_turn() {
        let mut t = Tracker::default();
        t.observe(&running(), 0);
        t.signal(&stats(10, true), 10);
        t.observe(&result(false), 10);
        assert_eq!(t.activity().step, None);
        t.observe(&ChatEvent::Queue { uuid: "q".into(), state: QueueState::Started }, 20);
        assert_eq!(t.activity().step, Some(Step::Working));
        assert_eq!((t.activity().turn_since, t.activity().end.clone()), (Some(20), None));
    }

    #[test]
    fn a_request_with_no_prompt_begins_a_turn() {
        let mut t = Tracker::default();
        assert_eq!(t.signal(&Signal::Requesting, 40).and_then(|a| a.turn_since), Some(40));
    }

    #[test]
    fn idle_without_a_result_clears_the_turn_and_leaves_no_end() {
        let mut t = Tracker::default();
        t.observe(&running(), 0);
        t.observe(&stream(), 1);
        t.observe(&start(0, tool("a", "Bash")), 2);
        t.observe(&stop(0), 3);
        t.observe(&idle(), 4);
        assert_eq!(t.activity(), &Activity::default());
        t.observe(&running(), 10);
        assert_eq!(t.activity().step, Some(Step::Working), "no call of the last turn runs on");
    }

    #[test]
    fn background_tasks_outlive_the_turn_until_the_set_empties() {
        let mut t = Tracker::default();
        t.observe(&running(), 0);
        t.signal(&Signal::Background { count: 1 }, 5);
        t.signal(&stats(10, false), 10);
        t.observe(&result(true), 10);
        t.observe(&idle(), 11);
        assert_eq!(t.activity().background, 1);
        assert!(t.activity().end.is_some());
        assert_eq!(t.signal(&Signal::Background { count: 0 }, 20).map(|a| a.background), Some(0));
        assert_eq!(t.signal(&Signal::Background { count: 0 }, 21), None);
    }

    #[test]
    fn exit_empties_everything() {
        let mut t = Tracker::default();
        t.observe(&running(), 0);
        t.signal(&Signal::Background { count: 2 }, 1);
        t.signal(&Signal::Compacting, 2);
        let exit = ChatEvent::Exit { code: Some(1), stderr: String::new(), closed: false };
        assert_eq!(t.observe(&exit, 3), Some(Activity::default()));
        t.observe(&running(), 4);
        assert_eq!(t.activity().step, Some(Step::Working), "nothing of the dead host carries over");
    }

    #[test]
    fn indexes_belong_to_their_message() {
        let mut t = Tracker::default();
        t.observe(&running(), 0);
        t.observe(&stream(), 1);
        t.observe(&start(0, tool("a", "Read")), 2);
        t.observe(&stop(0), 3);
        t.signal(&done("a"), 4);
        t.observe(&stream(), 5);
        t.observe(&start(0, BlockKind::Text), 6);
        t.observe(&stop(0), 7);
        assert_eq!(t.activity().step, Some(Step::Working), "a text block at a tool's old index runs nothing");
    }

    /// A recording's stdout lines with their times.
    fn stdout(name: &str) -> Vec<(i64, String)> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/chat/testdata/{name}.jsonl"));
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter_map(|v| Some((v["t"].as_i64()?, v["stdout"].as_str()?.to_string())))
            .collect()
    }

    fn recordings() -> Vec<String> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/chat/testdata");
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".jsonl").map(str::to_string))
            .collect();
        names.sort();
        names
    }

    /// One line as the host folds it, at the line's recorded time.
    struct Line {
        events: Vec<ChatEvent>,
        sent: Option<Activity>,
        after: Activity,
    }

    fn replay(name: &str) -> Vec<Line> {
        let mut tr = super::super::protocol::Translator::default();
        let mut t = Tracker::default();
        stdout(name)
            .into_iter()
            .map(|(at, line)| {
                let events = tr.feed(&line, at / 1000);
                let mut sent = None;
                for s in tr.take_signals() {
                    sent = t.signal(&s, at).or(sent);
                }
                for e in &events {
                    sent = t.observe(e, at).or(sent);
                }
                Line { events, sent, after: t.activity().clone() }
            })
            .collect()
    }

    /// The steps a recording passes through, each once in a row.
    fn steps_of(lines: &[Line]) -> Vec<Option<Step>> {
        let mut steps: Vec<Option<Step>> = vec![];
        for l in lines.iter().filter(|l| l.sent.is_some()) {
            if steps.last() != Some(&l.after.step) {
                steps.push(l.after.step.clone());
            }
        }
        steps
    }

    #[test]
    fn activity_turn_names_each_recorded_step() {
        let steps = steps_of(&replay("activity-turn"));
        let server = |attempt, delay_ms| Some(Step::Retrying { attempt, max: 10, delay_ms, cause: RetryCause::Server });
        let first: Vec<Option<Step>> = steps.iter().take_while(|s| s.is_some()).cloned().collect();
        let names: Vec<&str> = first
            .iter()
            .map(|s| match s.as_ref().unwrap() {
                Step::Working => "working",
                Step::Thinking { .. } => "thinking",
                Step::Writing => "writing",
                Step::Preparing { .. } => "preparing",
                Step::Running { .. } => "running",
                Step::Waiting => "waiting",
                Step::Compacting => "compacting",
                Step::Retrying { .. } => "retrying",
            })
            .collect();
        assert_eq!(first[1], server(1, 555));
        assert_eq!(first[2], server(2, 1033));
        let mut seen = names.clone();
        seen.dedup();
        assert_eq!(
            seen,
            ["working", "retrying", "working", "thinking", "working", "preparing", "running", "working", "thinking", "working", "writing", "working"],
            "{first:?}"
        );
        assert!(first.contains(&Some(running_tools(&["Bash"]))));
        assert!(first.contains(&Some(Step::Thinking { tokens: Some(50) })) && first.contains(&Some(Step::Thinking { tokens: Some(294) })));
    }

    #[test]
    fn activity_turn_through_dispatch_ends_with_each_results_duration() {
        let shared = super::super::host::Shared::default();
        let mut ends = vec![];
        for (_, line) in stdout("activity-turn") {
            let d = super::super::host::dispatch(&line, 0, &shared);
            let result = d.events.iter().position(|e| matches!(e.event, ChatEvent::Result { .. }));
            let activity = d.events.iter().position(|e| matches!(e.event, ChatEvent::Activity { .. }));
            if let Some(r) = result {
                let a = activity.expect("a result changes the activity");
                assert!(a > r && d.events[a].seq > d.events[r].seq, "the activity follows the line's events, numbered after them");
                let ChatEvent::Activity { activity } = &d.events[a].event else { unreachable!() };
                ends.push(activity.end.clone());
            }
        }
        let done = |duration_ms| Some(TurnEnd { outcome: Outcome::Done, duration_ms });
        assert_eq!(ends, [done(23662), done(1225)]);
    }

    fn is_delta(e: &ChatEvent) -> bool {
        matches!(e, ChatEvent::TextDelta { .. } | ChatEvent::ThinkingDelta { .. } | ChatEvent::ToolInputDelta { .. })
    }

    #[test]
    fn over_every_recording_a_delta_sends_nothing_and_every_model_turn_ends() {
        for name in recordings() {
            let lines = replay(&name);
            for l in &lines {
                if !l.events.is_empty() && l.events.iter().all(is_delta) {
                    assert_eq!(l.sent, None, "{name}: an Activity for a delta");
                }
                match l.events.iter().find(|e| matches!(e, ChatEvent::Result { .. })) {
                    Some(ChatEvent::Result { local: false, interrupted, .. }) => {
                        let end = l.after.end.as_ref().unwrap_or_else(|| panic!("{name}: a model turn's result leaves an end"));
                        assert_eq!(end.outcome == Outcome::Stopped, *interrupted, "{name}: {end:?}");
                        assert_eq!((l.after.step.clone(), l.after.turn_since, l.after.step_since), (None, None, None), "{name}");
                    }
                    Some(ChatEvent::Result { local: true, .. }) => assert_eq!(l.after.end, None, "{name}: a local command leaves no end"),
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn interrupted_recordings_end_stopped() {
        for name in recordings().into_iter().filter(|n| n.starts_with("interrupt-")) {
            let ends: Vec<Outcome> = replay(&name).iter().filter_map(|l| l.sent.as_ref()?.end.as_ref().map(|e| e.outcome)).collect();
            assert!(ends.contains(&Outcome::Stopped), "{name}: {ends:?}");
        }
    }

    #[test]
    fn local_commands_compact_passes_through_compacting_and_leaves_no_end() {
        let lines = replay("local-commands");
        let at = lines.iter().position(|l| l.after.step == Some(Step::Compacting)).expect("/compact reads Compacting");
        let result = at + lines[at..].iter().position(|l| l.events.iter().any(|e| matches!(e, ChatEvent::Result { local: true, .. }))).unwrap();
        assert_eq!(lines[result].after.end, None);
        assert_eq!(lines[result].after.step, None);
    }

    /// The background count from the first result on: 1 while the task runs on, then 0 once the set empties.
    fn background_after_the_result(name: &str) -> Vec<u32> {
        let lines = replay(name);
        let first = lines.iter().position(|l| l.events.iter().any(|e| matches!(e, ChatEvent::Result { .. }))).unwrap();
        let mut counts: Vec<u32> = lines[first..].iter().map(|l| l.after.background).collect();
        counts.dedup();
        counts
    }

    #[test]
    fn a_background_task_outlives_its_turn_until_the_set_empties() {
        assert_eq!(background_after_the_result("subagent"), [1, 0]);
        assert_eq!(background_after_the_result("background"), [1, 0]);
        let lines = replay("background");
        let first = lines.iter().position(|l| l.events.iter().any(|e| matches!(e, ChatEvent::Result { .. }))).unwrap();
        assert!(lines[first].after.end.is_some(), "the end line shows beside the task");
    }

    #[test]
    fn a_foreground_bash_task_is_not_in_the_background() {
        let lines = replay("control");
        let running = lines.iter().position(|l| matches!(&l.after.step, Some(Step::Running { tools }) if tools == &["Bash"])).unwrap();
        let next = running + lines[running..].iter().position(|l| l.after.step != lines[running].after.step).unwrap();
        assert!(lines[running..next].iter().all(|l| l.after.background == 0), "the sleep's task_started counts nothing");
    }

    /// `queue-send-now-all`: a send-now moves a running foreground Bash call to the background, which enters the set.
    #[test]
    fn a_call_moved_to_the_background_leaves_the_running_calls_and_counts_until_the_set_empties() {
        let lines = replay("queue-send-now-all");
        let mut counts: Vec<u32> = lines.iter().map(|l| l.after.background).collect();
        counts.dedup();
        assert_eq!(counts, [0, 1, 0]);
        let moved = lines.iter().position(|l| l.after.background == 1).unwrap();
        assert_eq!(lines[moved].after.step, Some(running_tools(&["Bash"])), "still the running call as it moves");
        let back = stdout("queue-send-now-all").iter().position(|(_, l)| l.contains("Command was moved to the background")).unwrap();
        assert!(back > moved);
        assert!(lines[moved..back].iter().all(|l| l.after.step == Some(running_tools(&["Bash"]))));
        assert!(!matches!(lines[back].after.step, Some(Step::Running { .. })), "its moved-to-the-background result ends the call");
    }

    #[test]
    fn calls_that_run_one_after_another_never_read_together() {
        for name in recordings().into_iter().filter(|n| n != "two-requests") {
            for l in replay(&name) {
                if let Some(Step::Running { tools }) = &l.after.step {
                    assert_eq!(tools.len(), 1, "{name}: no other recording holds two running calls: {tools:?}");
                }
            }
        }
        let steps = steps_of(&replay("tools-parallel"));
        let reads = steps.iter().filter(|s| **s == Some(running_tools(&["Read"]))).count();
        assert_eq!(reads, 3, "{steps:?}");
    }

    /// `two-requests`: a Bash call held back behind a question runs beside it from the answer to the question's result.
    #[test]
    fn a_call_held_back_behind_a_question_runs_from_its_own_answer() {
        let lines = replay("two-requests");
        let times = stdout("two-requests");
        let steps = steps_of(&lines);
        let both = running_tools(&["AskUserQuestion", "Bash"]);
        let tail: Vec<Option<Step>> = steps.iter().skip_while(|s| **s != Some(Step::Waiting)).cloned().collect();
        let bash = Some(running_tools(&["Bash"]));
        assert_eq!(
            tail[..6],
            [Some(Step::Waiting), Some(both), bash.clone(), Some(Step::Waiting), bash.clone(), Some(Step::Working)],
            "{steps:?}"
        );
        let second = lines.iter().rposition(|l| l.after.step == Some(Step::Waiting)).unwrap() + 1;
        assert_eq!(lines[second].after.step, bash);
        assert_eq!(lines[second].after.step_since, Some(times[second].0), "from the second answer");
    }

    #[test]
    fn perm_bash_runs_its_call_from_the_answer() {
        let lines = replay("perm-bash");
        let waiting = lines.iter().position(|l| l.after.step == Some(Step::Waiting)).expect("the permission waits");
        let answered = waiting + lines[waiting..].iter().position(|l| l.after.step != Some(Step::Waiting)).unwrap();
        assert_eq!(lines[answered].after.step, Some(running_tools(&["Bash"])));
        let at = stdout("perm-bash")[answered].0;
        assert_eq!(lines[answered].after.step_since, Some(at), "the call's time starts at the answer");
    }
}
