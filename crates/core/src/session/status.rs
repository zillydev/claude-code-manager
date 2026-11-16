//! A session's status as one state machine: [`step`] folds every [`Input`] into a [`SessionState`],
//! [`verdict`] reads it out. Statechart: `docs/superpowers/specs/2026-11-16-session-status-machine-design.md`.

use serde::Serialize;

use super::event::{Block, Event, UserBlock, USER_BLOCKING_TOOLS};

/// A mid-turn session ccm isn't running counts as running until its last sign of life is this
/// old. Generous, because a thinking pause writes nothing; a finished turn ends "running" at once.
pub const RUNNING_STALE_SECS: i64 = 180;

/// How long after claude's last burst of output in ccm's terminal it still counts as working.
/// Working output is bursty, with 2–4 s gaps measured inside one turn.
pub const BUSY_QUIET_SECS: i64 = 10;

/// What one conversation line of the session file says about whose move it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Line {
    /// A user-role line that hands claude the next move: a prompt, a task notification.
    Prompt,
    /// A tool's result: claude carries on.
    ToolResult,
    /// An assistant line that continues the turn: `tool_use`, `pause_turn`, or not yet finished.
    Continues,
    /// An assistant line parked on a [user-blocking tool](USER_BLOCKING_TOOLS).
    Question,
    /// An assistant line that ended the turn: any other `stop_reason` (`end_turn`,
    /// `stop_sequence`, `max_tokens`, `refusal`, ...).
    Reply,
    /// The user interrupted: `[Request interrupted by user…]`, with or without the id of the
    /// message it cut short.
    Interrupt,
    /// Claude Code's synthetic record of an API failure (`isApiErrorMessage`).
    ApiError,
    /// A subagent's line. Its questions and replies never reach the user, so claude is working.
    Sidechain,
}

impl Line {
    /// Classify a session-file event. `None` for lines that are not conversation turns: meta
    /// user lines, synthetic assistant filler, titles, system lines, and any line without a time.
    pub fn of(ev: &Event) -> Option<Line> {
        ev.timestamp()?;
        match ev {
            Event::User(u) if u.is_meta.unwrap_or(false) => None,
            Event::User(u) if u.is_sidechain => Some(Line::Sidechain),
            Event::User(u) if u.is_interrupt() => Some(Line::Interrupt),
            Event::User(u) => Some(match &u.message.content {
                super::event::MessageContent::Blocks(b)
                    if b.iter().any(|b| matches!(b, UserBlock::ToolResult { .. })) =>
                {
                    Line::ToolResult
                }
                _ => Line::Prompt,
            }),
            Event::Assistant(a) if a.message.model.as_deref() == Some("<synthetic>") && !a.is_api_error => None,
            Event::Assistant(a) if a.is_sidechain => Some(Line::Sidechain),
            Event::Assistant(a) if a.is_api_error => Some(Line::ApiError),
            // Listing the reasons that continue a turn, not the ones that end it, keeps a rarer
            // reason from reading as "still working" forever.
            Event::Assistant(a) => Some(match a.message.stop_reason.as_deref() {
                Some("tool_use") | Some("pause_turn") | None => {
                    let parks = a.message.content.iter().any(|b| {
                        matches!(b, Block::ToolUse { name, .. } if USER_BLOCKING_TOOLS.contains(&name.as_str()))
                    });
                    if parks {
                        Line::Question
                    } else {
                        Line::Continues
                    }
                }
                Some(_) => Line::Reply,
            }),
            _ => None,
        }
    }

    /// Whether the turn is the user's once this line is the newest.
    pub fn hands_turn_to_user(self) -> bool {
        matches!(self, Line::Question | Line::Reply | Line::Interrupt | Line::ApiError)
    }
}

/// What a Claude Code hook event, relayed by the ccm-status plugin, says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum HookSignal {
    /// `UserPromptSubmit`.
    Prompted,
    /// A question, plan or permission card went up: `PreToolUse` of a user-blocking tool,
    /// `PermissionRequest`, or a `permission_prompt` notification.
    Asked,
    /// `PostToolUse` of a user-blocking tool: the card was answered.
    Answered,
    /// `Stop` or `StopFailure`.
    Stopped,
    /// `SessionStart` (other than a mid-turn compaction) or `SessionEnd`: what was known is stale.
    Reset,
}

impl HookSignal {
    /// Map a relayed hook event's fields; `None` for events that say nothing about status.
    pub fn of(event: &str, tool: &str, notif: &str, src: &str) -> Option<HookSignal> {
        let card = USER_BLOCKING_TOOLS.contains(&tool);
        Some(match event {
            "UserPromptSubmit" => HookSignal::Prompted,
            "PreToolUse" if card => HookSignal::Asked,
            "PermissionRequest" => HookSignal::Asked,
            "Notification" if notif == "permission_prompt" => HookSignal::Asked,
            "PostToolUse" if card => HookSignal::Answered,
            "Stop" | "StopFailure" => HookSignal::Stopped,
            "SessionStart" if src != "compact" => HookSignal::Reset,
            "SessionEnd" => HookSignal::Reset,
            _ => return None,
        })
    }
}

/// Claude's own state report from ccm's terminal (Program Status Protocol, `OSC 7501`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReportState {
    Working,
    Blocked,
    Done,
    Idle,
    Error,
}

impl ReportState {
    pub fn parse(s: &str) -> Option<ReportState> {
        Some(match s {
            "working" => ReportState::Working,
            "blocked" => ReportState::Blocked,
            "done" => ReportState::Done,
            "idle" => ReportState::Idle,
            "error" => ReportState::Error,
            _ => return None,
        })
    }
}

/// One signal about one session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Input {
    /// A conversation line of the session file, timestamped.
    Line { at: i64, line: Line },
    /// A hook event, relayed.
    Hook { at: i64, signal: HookSignal },
    /// Claude's report from ccm's terminal; `None` is its `clear`.
    Report { at: i64, state: Option<ReportState> },
    /// ccm started this session's `claude` in a terminal.
    Spawned { at: i64 },
    /// A burst of claude-authored output in that terminal (not an echo of the user's keys).
    Output { at: i64 },
    /// A bare Esc or Ctrl-C typed into that terminal.
    InterruptKey { at: i64 },
    /// That terminal's `claude` exited, or ccm closed it.
    Exited { at: i64 },
    /// The user looked at the session up to this time.
    Viewed { at: i64 },
}

impl Input {
    pub fn at(&self) -> i64 {
        match *self {
            Input::Line { at, .. }
            | Input::Hook { at, .. }
            | Input::Report { at, .. }
            | Input::Spawned { at }
            | Input::Output { at }
            | Input::InterruptKey { at }
            | Input::Exited { at }
            | Input::Viewed { at } => at,
        }
    }
}

/// The session file's region: whose move its newest conversation line leaves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "turn", rename_all = "lowercase")]
pub enum FileTurn {
    /// No conversation line yet.
    #[default]
    Empty,
    /// Claude's move since `at`.
    Claude { at: i64 },
    /// The user's move since `at`.
    User { at: i64 },
}

impl FileTurn {
    /// The region as the cheap tail probe and the full parse report it: the newest turn's time
    /// and whether it hands the turn to the user.
    pub fn from_last(at: Option<i64>, awaiting: bool) -> FileTurn {
        match at {
            None => FileTurn::Empty,
            Some(at) if awaiting => FileTurn::User { at },
            Some(at) => FileTurn::Claude { at },
        }
    }

    pub fn step(self, line: Line, at: i64) -> FileTurn {
        if line.hands_turn_to_user() {
            FileTurn::User { at }
        } else {
            FileTurn::Claude { at }
        }
    }

    pub fn last_at(self) -> Option<i64> {
        match self {
            FileTurn::Empty => None,
            FileTurn::Claude { at } | FileTurn::User { at } => Some(at),
        }
    }

    pub fn awaiting(self) -> bool {
        matches!(self, FileTurn::User { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HookPhase {
    Running,
    /// A question, plan or permission card is on screen.
    Attention,
    Awaiting,
}

/// The hooks' region: the phase they last put the session in, when it entered it, and the newest signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct Hook {
    pub phase: HookPhase,
    /// When the session ENTERED this phase: repeats don't re-date it, so "your turn since" stays
    /// the moment the card first appeared.
    pub since: i64,
    /// The newest signal, a repeat included: whether the hooks still speak for the session.
    pub last: i64,
}

impl Hook {
    pub fn step(prev: Option<Hook>, signal: HookSignal, at: i64) -> Option<Hook> {
        let phase = match signal {
            HookSignal::Prompted | HookSignal::Answered => HookPhase::Running,
            HookSignal::Asked => HookPhase::Attention,
            HookSignal::Stopped => HookPhase::Awaiting,
            HookSignal::Reset => return None,
        };
        let since = prev.filter(|h| h.phase == phase).map_or(at, |h| h.since);
        Some(Hook { phase, since, last: at })
    }
}

/// The report's region: claude's last reported state, and when it entered it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct Report {
    pub state: ReportState,
    pub since: i64,
}

impl Report {
    pub fn step(prev: Option<Report>, state: Option<ReportState>, at: i64) -> Option<Report> {
        let state = state?;
        let since = prev.filter(|r| r.state == state).map_or(at, |r| r.since);
        Some(Report { state, since })
    }
}

/// The terminal's region while ccm runs the session's `claude`. Times are 0 until they happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct Terminal {
    pub started_at: i64,
    /// Claude's last burst of its own output.
    pub busy_at: i64,
    /// The user's last bare Esc / Ctrl-C.
    pub interrupt_at: i64,
}

/// Everything the machine knows about one session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub struct SessionState {
    pub file: FileTurn,
    pub hook: Option<Hook>,
    /// Only while `terminal` is: the report lives on ccm's PTY.
    pub report: Option<Report>,
    /// `None` while ccm isn't running the session.
    pub terminal: Option<Terminal>,
    /// When ccm's terminal for it last exited; nothing older shows claude working.
    pub exited_at: Option<i64>,
    /// The latest time the user has seen; `None` if never opened in ccm.
    pub viewed: Option<i64>,
}

/// The one transition function.
pub fn step(mut s: SessionState, input: &Input) -> SessionState {
    match *input {
        Input::Line { at, line } => s.file = s.file.step(line, at),
        Input::Hook { at, signal } => s.hook = Hook::step(s.hook, signal, at),
        Input::Report { at, state } => {
            if s.terminal.is_some() {
                s.report = Report::step(s.report, state, at);
            }
        }
        Input::Spawned { at } => {
            s.terminal = Some(Terminal { started_at: at, busy_at: 0, interrupt_at: 0 });
            s.report = None;
            s.exited_at = None;
        }
        Input::Output { at } => {
            if let Some(t) = &mut s.terminal {
                t.busy_at = at;
            }
        }
        Input::InterruptKey { at } => {
            if let Some(t) = &mut s.terminal {
                t.interrupt_at = at;
            }
        }
        Input::Exited { at } => {
            s.terminal = None;
            s.report = None;
            s.exited_at = Some(at);
        }
        Input::Viewed { at } => s.viewed = Some(s.viewed.map_or(at, |v| v.max(at))),
    }
    s
}

/// What the session is doing, read out of its state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Status {
    /// No conversation yet, and ccm isn't running it.
    #[default]
    Empty,
    /// Claude is working.
    Running,
    /// Claude's move by the file, but nothing shows it working.
    Stalled,
    /// The user's move since `since`; `unread` when that is newer than their last view.
    YourTurn { since: i64, unread: bool },
}

/// The three states ccm shows and publishes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Indicator {
    Running,
    Unread,
    #[default]
    Idle,
}

impl Status {
    pub fn indicator(self) -> Indicator {
        match self {
            Status::Running => Indicator::Running,
            Status::YourTurn { unread: true, .. } => Indicator::Unread,
            Status::Empty | Status::Stalled | Status::YourTurn { unread: false, .. } => Indicator::Idle,
        }
    }
}

/// A session's status and the facts published beside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub struct Verdict {
    pub status: Status,
    pub indicator: Indicator,
    /// The user's move by the file, or by an Esc in ccm's terminal newer than it.
    pub awaiting_input: bool,
    /// The file's newest turn, or the Esc or spawn standing in for it.
    pub last_event_at: Option<i64>,
    /// Viewing the session up to this time makes it read.
    pub seen_at: i64,
}

/// Read the state out at `now`.
pub fn verdict(s: &SessionState, now: i64) -> Verdict {
    // Whose move it is: the file's newest turn, or the spawn of a hosted session with none yet.
    let (mut at, mut awaiting) = match (s.file, s.terminal) {
        (FileTurn::Claude { at }, _) => (at, false),
        (FileTurn::User { at }, _) => (at, true),
        (FileTurn::Empty, Some(t)) => (t.started_at, true),
        (FileTurn::Empty, None) => {
            let status = Status::Empty;
            return Verdict {
                status,
                indicator: status.indicator(),
                awaiting_input: false,
                last_event_at: None,
                seen_at: 0,
            };
        }
    };
    // Esc before the first token writes no marker and fires no hook: the keystroke is the only
    // witness, and it ends the turn as the marker would.
    if let Some(t) = s.terminal {
        if !awaiting && t.interrupt_at > at {
            at = t.interrupt_at;
            awaiting = true;
        }
    }
    let (running, waiting_since) = speaker(s, at, awaiting, now);
    let status = if running {
        Status::Running
    } else if awaiting || waiting_since.is_some() {
        let since = waiting_since.unwrap_or(at);
        Status::YourTurn { since, unread: s.viewed.is_some_and(|v| since > v) }
    } else {
        Status::Stalled
    };
    let seen_at = match status {
        Status::YourTurn { since, .. } => since.max(at),
        _ => at,
    };
    Verdict { status, indicator: status.indicator(), awaiting_input: awaiting, last_event_at: Some(at), seen_at }
}

/// Whether claude is working, and since when it has been waiting on the user if a source can
/// date a wait the file can't show. The first source in force decides.
fn speaker(s: &SessionState, at: i64, awaiting: bool, now: i64) -> (bool, Option<i64>) {
    // Claude's own report states what everything below only infers. `idle` leaves the file's
    // verdict standing.
    if let (Some(r), Some(_)) = (s.report, s.terminal) {
        let waiting = matches!(r.state, ReportState::Blocked | ReportState::Done | ReportState::Error);
        return (r.state == ReportState::Working, waiting.then_some(r.since));
    }
    // A hook is in force while its newest signal is at least as new as the file's turn. A running
    // phase also survives the turn's own tool lines: only a turn-ending line refutes it.
    let hook = s.hook.filter(|h| h.last >= at || (h.phase == HookPhase::Running && !awaiting));
    // Unhosted, nothing proves the process alive: a sign of life counts while fresh and newer
    // than the exit ccm saw.
    let alive = |sign: i64| now - sign < RUNNING_STALE_SECS && s.exited_at.is_none_or(|e| sign > e);
    if let Some(h) = hook {
        let alive = s.terminal.is_some() || alive(h.last.max(at));
        // A card re-signalled after the file moved on is a new one: its wait can't predate that line.
        return (h.phase == HookPhase::Running && alive, (h.phase != HookPhase::Running).then_some(h.since.max(at)));
    }
    match s.terminal {
        // Claude's TUI talks while it works and falls silent when it waits, including on a
        // question the file records only once answered.
        Some(t) => {
            let busy = now - t.busy_at < BUSY_QUIET_SECS;
            (!awaiting && busy, (!awaiting && !busy).then_some(t.busy_at))
        }
        None => (!awaiting && alive(at), None),
    }
}
