//! The session status machine (`session::status`): one regression test per fix it absorbs, the
//! statechart's arrows, and property tests over random input sequences.

use claude_code_manager_core::session::event::Event;
use claude_code_manager_core::session::status::{
    step, verdict, FileTurn, Hook, HookPhase, HookSignal, Indicator, Input, Line, Report, ReportState,
    SessionState, Status, Terminal, BUSY_QUIET_SECS, RUNNING_STALE_SECS,
};

fn ev(json: &str) -> Event {
    serde_json::from_str(json).unwrap()
}

fn line_of(json: &str) -> Option<Line> {
    Line::of(&ev(json))
}

fn run(inputs: &[Input]) -> SessionState {
    inputs.iter().fold(SessionState::default(), step)
}

fn ind(s: &SessionState, now: i64) -> Indicator {
    verdict(s, now).indicator
}

fn assistant(stop: Option<&str>, content: &str) -> String {
    let stop = stop.map_or(String::new(), |s| format!(r#""stop_reason":"{s}","#));
    format!(
        r#"{{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000f1","timestamp":"2026-08-21T13:29:12.117Z","isSidechain":false,"message":{{"role":"assistant",{stop}"content":{content}}}}}"#
    )
}

const TEXT: &str = r#"[{"type":"text","text":"done"}]"#;
const BASH: &str = r#"[{"type":"tool_use","id":"t1","name":"Bash","input":{}}]"#;
const ASK: &str = r#"[{"type":"tool_use","id":"t1","name":"AskUserQuestion","input":{}}]"#;

fn file(file: FileTurn) -> SessionState {
    SessionState { file, ..Default::default() }
}
fn claude(at: i64) -> FileTurn {
    FileTurn::Claude { at }
}
fn user(at: i64) -> FileTurn {
    FileTurn::User { at }
}
fn term(busy_at: i64) -> Option<Terminal> {
    Some(Terminal { started_at: 1, busy_at, interrupt_at: 0 })
}
fn hook(phase: HookPhase, since: i64) -> Option<Hook> {
    Some(Hook { phase, since, last: since })
}

// ---- One regression test per fix the machine absorbs ----

/// fix(core): a stopped session is no longer stuck on "running", and API errors render.
#[test]
fn a_stopped_session_is_not_stuck_running() {
    // Session c52ce382: its last line is Claude Code's synthetic record of "Prompt is too long".
    let api_error = r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000f4","timestamp":"2026-08-21T13:29:12.117Z","isSidechain":false,"isApiErrorMessage":true,"message":{"role":"assistant","model":"<synthetic>","stop_reason":"stop_sequence","content":[{"type":"text","text":"Prompt is too long"}]}}"#;
    assert_eq!(line_of(api_error), Some(Line::ApiError));
    let s = run(&[
        Input::Line { at: 1000, line: Line::Continues },
        Input::Line { at: 1001, line: Line::ApiError },
    ]);
    assert_eq!(verdict(&s, 1002).status, Status::YourTurn { since: 1001, unread: false });

    // Every stop reason but the ones that continue a turn ends it.
    for stop in ["end_turn", "stop_sequence", "max_tokens", "refusal"] {
        assert_eq!(line_of(&assistant(Some(stop), TEXT)), Some(Line::Reply), "{stop}");
    }
    for stop in ["tool_use", "pause_turn"] {
        assert_eq!(line_of(&assistant(Some(stop), TEXT)), Some(Line::Continues), "{stop}");
    }
    assert_eq!(line_of(&assistant(None, TEXT)), Some(Line::Continues), "still streaming");

    // Ordinary synthetic filler is not a turn at all.
    let filler = r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000f5","timestamp":"2026-08-21T13:29:12.117Z","isSidechain":false,"message":{"role":"assistant","model":"<synthetic>","stop_reason":"stop_sequence","content":[{"type":"text","text":"(no content)"}]}}"#;
    assert_eq!(line_of(filler), None);
}

/// fix(core): a cancelled turn is the user's turn, not "running".
#[test]
fn a_cancelled_turn_is_the_users_turn() {
    let interrupt = r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000e1","parentUuid":"00000000-0000-0000-0000-0000000000e0","timestamp":"2026-08-20T23:28:34.090Z","isSidechain":false,"interruptedMessageId":"msg_x","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}}"#;
    assert_eq!(line_of(interrupt), Some(Line::Interrupt));
    let prompt = r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000e2","timestamp":"2026-08-20T23:28:35.090Z","isSidechain":false,"message":{"role":"user","content":"do the thing"}}"#;
    assert_eq!(line_of(prompt), Some(Line::Prompt));

    // Hosted and still repainting: the interrupt ends the turn all the same.
    let s = run(&[
        Input::Spawned { at: 900 },
        Input::Line { at: 1000, line: Line::Prompt },
        Input::Line { at: 1010, line: Line::Interrupt },
        Input::Output { at: 1011 },
    ]);
    assert_ne!(ind(&s, 1012), Indicator::Running);
}

/// fix(core): a pending question is the user's turn, not claude working.
#[test]
fn a_pending_question_is_the_users_turn() {
    assert_eq!(line_of(&assistant(Some("tool_use"), ASK)), Some(Line::Question));
    assert_eq!(line_of(&assistant(Some("tool_use"), BASH)), Some(Line::Continues), "a Bash call blocks on claude");
    let answer = r#"{"type":"user","uuid":"00000000-0000-0000-0000-000000000003","timestamp":"2026-06-22T10:01:00Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"picked"}]}}"#;
    assert_eq!(line_of(answer), Some(Line::ToolResult));
    let sidechain_q = r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-000000000002","isSidechain":true,"timestamp":"2026-06-22T10:00:09Z","message":{"stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"AskUserQuestion","input":{}}]}}"#;
    assert_eq!(line_of(sidechain_q), Some(Line::Sidechain), "a subagent's question never reaches the user");

    let asked = run(&[Input::Line { at: 1000, line: Line::Prompt }, Input::Line { at: 1009, line: Line::Question }]);
    assert_eq!(verdict(&asked, 1010).status, Status::YourTurn { since: 1009, unread: false });
    let answered = step(asked, &Input::Line { at: 1060, line: Line::ToolResult });
    assert_eq!(ind(&answered, 1061), Indicator::Running);
}

/// fix: every shape of interrupt ends the turn.
#[test]
fn every_shape_of_interrupt_ends_the_turn() {
    for text in ["[Request interrupted by user]", "[Request interrupted by user for tool use]"] {
        let no_id = format!(
            r#"{{"type":"user","uuid":"00000000-0000-0000-0000-0000000000e3","parentUuid":"00000000-0000-0000-0000-0000000000e2","timestamp":"2026-09-08T22:15:45.000Z","isSidechain":false,"entrypoint":"cli","promptId":"p1","session_id":"s","message":{{"role":"user","content":[{{"type":"text","text":"{text}"}}]}}}}"#
        );
        assert_eq!(line_of(&no_id), Some(Line::Interrupt), "{text}");
    }
    let quoting = r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000e4","timestamp":"2026-09-08T22:15:46.000Z","isSidechain":false,"message":{"role":"user","content":"why did [Request interrupted by user] appear?"}}"#;
    assert_eq!(line_of(quoting), Some(Line::Prompt));

    // Esc before the first token: no marker, no hook, the PTY alive and quiet. Only the keystroke knows.
    let escaped = SessionState {
        file: claude(1000),
        hook: hook(HookPhase::Running, 1000),
        terminal: Some(Terminal { started_at: 1, busy_at: 1001, interrupt_at: 1001 }),
        viewed: Some(900),
        ..Default::default()
    };
    assert_eq!(verdict(&escaped, 1100).status, Status::YourTurn { since: 1001, unread: true });
    assert_eq!(ind(&step(escaped, &Input::Viewed { at: 1001 }), 1100), Indicator::Idle, "you pressed it, so you've seen it");

    // An Esc at an idle prompt is not news.
    let idle = SessionState {
        file: user(1000),
        hook: hook(HookPhase::Awaiting, 1000),
        terminal: Some(Terminal { started_at: 1, busy_at: 999, interrupt_at: 1050 }),
        viewed: Some(1000),
        ..Default::default()
    };
    assert_eq!(ind(&idle, 1100), Indicator::Idle);
    // A file line newer than the Esc outranks it.
    let later = SessionState {
        file: claude(1080),
        terminal: Some(Terminal { started_at: 1, busy_at: 1084, interrupt_at: 1050 }),
        viewed: Some(900),
        ..Default::default()
    };
    assert_eq!(ind(&later, 1085), Indicator::Running);
}

/// fix(app): a hook "running" phase survives the turn's own tool lines.
#[test]
fn a_hook_running_phase_survives_the_turns_tool_lines() {
    // Prompt at 1000, tool lines up to 1200, terminal silent since 1160 (a long API wait).
    let mid_turn = SessionState {
        file: claude(1200),
        hook: hook(HookPhase::Running, 1000),
        terminal: term(1160),
        viewed: Some(900),
        ..Default::default()
    };
    assert_eq!(ind(&mid_turn, 1205), Indicator::Running);
    // Only a turn-ending line refutes it.
    let done = SessionState { file: user(1200), ..mid_turn };
    assert_eq!(ind(&done, 1205), Indicator::Unread);
    // Unhosted, it decays from the last sign of life, not from the prompt.
    let unhosted = SessionState { file: claude(1500), hook: hook(HookPhase::Running, 1000), ..Default::default() };
    assert_eq!(ind(&unhosted, 1600), Indicator::Running);
    assert_eq!(ind(&unhosted, 1700), Indicator::Idle);
}

/// fix(app): a long tool call no longer drops the running indicator.
#[test]
fn a_long_tool_call_keeps_running() {
    let building = SessionState { file: claude(1000), terminal: term(1000 + 3599), ..Default::default() };
    assert_eq!(ind(&building, 1000 + 3600), Indicator::Running, "a busy terminal outlasts any backstop");
    assert_eq!(ind(&SessionState { file: user(1000), ..building }, 1001), Indicator::Idle, "a finished turn ends it at once");

    // Unhosted: a thinking pause stays running; only the backstop ends it.
    assert_eq!(ind(&file(claude(1000)), 1060), Indicator::Running);
    assert_eq!(ind(&file(claude(1000)), 1000 + RUNNING_STALE_SECS + 1), Indicator::Idle);
}

/// fix(app): a session that has gone quiet could never be marked read.
#[test]
fn a_quiet_session_can_be_marked_read() {
    // 5ca3cda0: last viewed 929 s ago, last turn 488 s ago, nothing live about it.
    let now = 1_787_300_000;
    let s = SessionState { file: user(now - 488), viewed: Some(now - 929), ..Default::default() };
    let v = verdict(&s, now);
    assert_eq!(v.indicator, Indicator::Unread);
    assert_eq!(ind(&step(s, &Input::Viewed { at: v.seen_at }), now), Indicator::Idle);
}

/// fix(app): a hosted session's indicator tracks claude, not its screen.
#[test]
fn a_hosted_sessions_indicator_tracks_claude_not_its_screen() {
    // Parked on a question the file hasn't recorded: it still ends on the prompt at 1000.
    let quiet = SessionState { file: claude(1000), terminal: term(990), ..Default::default() };
    assert_eq!(ind(&quiet, 1900), Indicator::Idle);
    assert_eq!(ind(&quiet, 1005), Indicator::Idle, "the terminal outranks the mtime guess");
    assert_eq!(ind(&file(claude(1000)), 1005), Indicator::Running, "unhosted keeps the guess");

    // Worked until 1050, silent since: unread, dated from when it went quiet.
    let parked = SessionState { file: claude(1000), terminal: term(1050), viewed: Some(1000), ..Default::default() };
    assert_eq!(verdict(&parked, 1100).status, Status::YourTurn { since: 1050, unread: true });
    assert_eq!(ind(&SessionState { viewed: Some(1060), ..parked }, 1100), Indicator::Idle);
    assert_eq!(ind(&SessionState { terminal: term(1099), ..parked }, 1100), Indicator::Running);
    assert_eq!(ind(&SessionState { terminal: None, ..parked }, 1100), Indicator::Running, "unhosted can't see a question");
}

/// fix(app): a task notification ends the reply in compact view. For status, it hands claude the move.
#[test]
fn a_task_notification_hands_claude_the_move() {
    let tn = r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000a1","timestamp":"2026-09-01T10:00:00Z","isSidechain":false,"message":{"role":"user","content":"<task-notification>\n<status>completed</status>\n<summary>did X</summary>\n</task-notification>"}}"#;
    assert_eq!(line_of(tn), Some(Line::Prompt));
    let s = run(&[Input::Line { at: 1000, line: Line::Reply }, Input::Line { at: 1100, line: Line::Prompt }]);
    assert_eq!(ind(&s, 1101), Indicator::Running);
    let s = step(s, &Input::Line { at: 1110, line: Line::Reply });
    assert!(matches!(verdict(&s, 1111).status, Status::YourTurn { since: 1110, .. }));
}

/// feat(app): let claude report session state itself, via opt-in hooks.
#[test]
fn hook_phases() {
    // A card on screen is your turn the moment it appears, even while the TUI repaints.
    let card = SessionState {
        file: claude(1000),
        hook: hook(HookPhase::Attention, 1050),
        terminal: term(1090),
        viewed: Some(1000),
        ..Default::default()
    };
    assert_eq!(verdict(&card, 1100).status, Status::YourTurn { since: 1050, unread: true });
    // Running through a silent tool call.
    let silent = SessionState { file: claude(1000), hook: hook(HookPhase::Running, 1001), terminal: term(1010), ..Default::default() };
    assert_eq!(ind(&silent, 1100), Indicator::Running);
    // Awaiting is unread at once, and viewing clears it.
    let stopped = SessionState {
        file: claude(1000),
        hook: hook(HookPhase::Awaiting, 1003),
        terminal: term(1002),
        viewed: Some(1000),
        ..Default::default()
    };
    assert_eq!(ind(&stopped, 1004), Indicator::Unread);
    assert_eq!(ind(&SessionState { viewed: Some(1005), ..stopped }, 1010), Indicator::Idle);
    // A hook that hasn't seen the file's newest line defers to inference.
    let stale = SessionState { file: claude(1080), hook: hook(HookPhase::Attention, 1050), ..Default::default() };
    assert_eq!(ind(&stale, 1085), Indicator::Running);
    // Unhosted running decays, so a SIGKILLed session (which fires no hook) can't strand.
    let killed = SessionState { file: claude(1000), hook: hook(HookPhase::Running, 1001), ..Default::default() };
    assert_eq!(ind(&killed, 1100), Indicator::Running);
    assert_eq!(ind(&killed, 1300), Indicator::Idle);
}

/// A second permission card in one turn. Hooks fire `PostToolUse` only for AskUserQuestion and
/// ExitPlanMode, so nothing ends the first card's phase before the second arrives.
#[test]
fn a_second_permission_card_is_the_users_turn() {
    let h = |at, signal| Input::Hook { at, signal };
    let l = |at, line| Input::Line { at, line };
    let first = run(&[
        h(1000, HookSignal::Prompted),
        l(1000, Line::Prompt),
        l(1005, Line::Continues),
        h(1005, HookSignal::Asked),
        Input::Viewed { at: 1006 },
    ]);
    assert_eq!(verdict(&first, 1006).status, Status::YourTurn { since: 1005, unread: false });
    let approved = step(first, &l(1010, Line::ToolResult));
    assert_eq!(ind(&approved, 1011), Indicator::Running);
    let second = [l(1015, Line::Continues), h(1015, HookSignal::Asked)].iter().fold(approved, step);
    assert_eq!(verdict(&second, 1016).status, Status::YourTurn { since: 1015, unread: true });
}

/// feat: Claude-reported status in ccm's terminal.
#[test]
fn claudes_own_report() {
    let reported = |state: ReportState, since: i64, file: FileTurn, viewed: i64| SessionState {
        file,
        // The byte meter says the opposite of the report.
        terminal: term(if state == ReportState::Working { 0 } else { 1099 }),
        report: Some(Report { state, since }),
        viewed: Some(viewed),
        ..Default::default()
    };
    assert_eq!(ind(&reported(ReportState::Working, 1000, claude(1000), 0), 9000), Indicator::Running);
    assert_eq!(ind(&reported(ReportState::Working, 1001, user(1000), 0), 1001), Indicator::Running, "even past a finished turn");
    for state in [ReportState::Blocked, ReportState::Done, ReportState::Error] {
        assert_eq!(ind(&reported(state, 1010, claude(1000), 1005), 1100), Indicator::Unread, "{state:?}");
        assert_eq!(ind(&reported(state, 1010, claude(1000), 1010), 1100), Indicator::Idle, "{state:?} seen");
    }
    // Idle leaves the file's verdict standing.
    assert_eq!(ind(&reported(ReportState::Idle, 1050, user(1000), 900), 1100), Indicator::Unread);
    assert_eq!(ind(&reported(ReportState::Idle, 1050, claude(1000), 1000), 1100), Indicator::Idle);
    // It outranks a hook that missed the interrupt.
    let s = SessionState { hook: hook(HookPhase::Running, 1000), ..reported(ReportState::Idle, 1005, claude(1000), 1000) };
    assert_eq!(ind(&s, 1010), Indicator::Idle);
    // Only a hosted session has one.
    let s = run(&[Input::Line { at: 1000, line: Line::Prompt }, Input::Report { at: 1000, state: Some(ReportState::Working) }]);
    assert_eq!(s.report, None);
}

/// fix: Open tab lists a new session before its first message.
#[test]
fn a_new_session_waits_on_the_user_through_its_boot_paint() {
    let s = run(&[Input::Spawned { at: 1000 }, Input::Output { at: 1001 }]);
    assert_eq!(verdict(&s, 1002).status, Status::YourTurn { since: 1000, unread: false });
    assert_eq!(verdict(&s, 1002).last_event_at, Some(1000));
    assert_eq!(verdict(&SessionState::default(), 1002).status, Status::Empty);
}

/// fix(webui): drive running/unread from turn-completeness, not write recency.
#[test]
fn turn_completeness_not_write_recency() {
    assert_eq!(ind(&file(claude(1000)), 1060), Indicator::Running, "a thinking pause");
    assert_eq!(ind(&file(user(1000)), 1001), Indicator::Idle, "finished a second ago");
    let seen = |v| SessionState { viewed: Some(v), ..file(user(1000)) };
    assert_eq!(ind(&seen(999), 9999), Indicator::Unread);
    assert_eq!(ind(&seen(1000), 9999), Indicator::Idle);
    assert_eq!(ind(&SessionState { viewed: Some(0), ..file(claude(1000)) }, 9999), Indicator::Idle, "never unread mid-turn");
}

#[test]
fn a_session_never_opened_is_never_unread() {
    assert_eq!(ind(&file(user(1000)), 1100), Indicator::Idle);
    let card = SessionState { file: claude(1000), hook: hook(HookPhase::Attention, 1050), ..Default::default() };
    assert_eq!(ind(&card, 1100), Indicator::Idle);
}

#[test]
fn hook_signals_map_from_relayed_events() {
    assert_eq!(HookSignal::of("UserPromptSubmit", "", "", ""), Some(HookSignal::Prompted));
    assert_eq!(HookSignal::of("PreToolUse", "AskUserQuestion", "", ""), Some(HookSignal::Asked));
    assert_eq!(HookSignal::of("PreToolUse", "ExitPlanMode", "", ""), Some(HookSignal::Asked));
    assert_eq!(HookSignal::of("PreToolUse", "Bash", "", ""), None);
    assert_eq!(HookSignal::of("PermissionRequest", "Bash", "", ""), Some(HookSignal::Asked));
    assert_eq!(HookSignal::of("Notification", "", "permission_prompt", ""), Some(HookSignal::Asked));
    assert_eq!(HookSignal::of("Notification", "", "idle_prompt", ""), None);
    assert_eq!(HookSignal::of("PostToolUse", "AskUserQuestion", "", ""), Some(HookSignal::Answered));
    assert_eq!(HookSignal::of("Stop", "", "", ""), Some(HookSignal::Stopped));
    assert_eq!(HookSignal::of("StopFailure", "", "", ""), Some(HookSignal::Stopped));
    assert_eq!(HookSignal::of("SessionStart", "", "", "resume"), Some(HookSignal::Reset));
    assert_eq!(HookSignal::of("SessionStart", "", "", "compact"), None, "mid-turn compaction keeps the phase");
    assert_eq!(HookSignal::of("SessionEnd", "", "", ""), Some(HookSignal::Reset));
}

// ---- The spec's "What a session shows" statechart, one row per arrow ----

fn shown(s: &SessionState, now: i64) -> &'static str {
    match verdict(s, now).status {
        Status::Empty => "Empty",
        Status::Running => "Running",
        Status::Stalled => "Stalled",
        Status::YourTurn { unread: true, .. } => "Unread",
        Status::YourTurn { unread: false, .. } => "Read",
    }
}

#[test]
fn the_statechart_arrows() {
    use HookSignal::*;
    use Line::*;
    let l = |at, line| Input::Line { at, line };
    let h = |at, signal| Input::Hook { at, signal };
    let r = |at, state| Input::Report { at, state: Some(state) };
    let hosted_running = [Input::Spawned { at: 990 }, l(1000, Prompt), Input::Output { at: 1001 }];
    let reporting = [Input::Spawned { at: 990 }, l(1000, Prompt), r(1000, ReportState::Working)];
    // (arrow as the diagram labels it, inputs before, the transition (None: time passing), read at, from, to)
    #[allow(clippy::type_complexity)]
    let arrows: Vec<(&str, Vec<Input>, Option<Input>, (i64, i64), &str, &str)> = vec![
        ("Empty --> YourTurn : Spawned", vec![], Some(Input::Spawned { at: 1000 }), (1000, 1001), "Empty", "Read"),
        ("Empty --> YourTurn : turn-ending line", vec![], Some(l(1000, Reply)), (1000, 1001), "Empty", "Read"),
        ("Empty --> Running : claude's-move line [alive]", vec![], Some(l(1000, Prompt)), (1000, 1001), "Empty", "Running"),
        ("Running --> YourTurn : turn-ending line", vec![l(1000, Prompt)], Some(l(1002, Reply)), (1001, 1003), "Running", "Read"),
        ("Running --> YourTurn : Esc in ccm's terminal", hosted_running.to_vec(), Some(Input::InterruptKey { at: 1003 }), (1002, 1004), "Running", "Read"),
        ("Running --> YourTurn : hook Asked", vec![l(1000, Prompt)], Some(h(1001, Asked)), (1001, 1002), "Running", "Read"),
        ("Running --> YourTurn : hook Stopped", vec![l(1000, Prompt)], Some(h(1001, Stopped)), (1001, 1002), "Running", "Read"),
        ("Running --> YourTurn : report blocked", reporting.to_vec(), Some(r(1005, ReportState::Blocked)), (1001, 1006), "Running", "Read"),
        ("Running --> YourTurn : report done", reporting.to_vec(), Some(r(1005, ReportState::Done)), (1001, 1006), "Running", "Read"),
        ("Running --> YourTurn : report error", reporting.to_vec(), Some(r(1005, ReportState::Error)), (1001, 1006), "Running", "Read"),
        ("Running --> YourTurn : 10 s without output [hosted, no hook or report]", hosted_running.to_vec(), None, (1002, 1001 + BUSY_QUIET_SECS), "Running", "Read"),
        ("Running --> Stalled : 180 s without a sign of life [not hosted]", vec![l(1000, Prompt)], None, (1001, 1000 + RUNNING_STALE_SECS), "Running", "Stalled"),
        ("Running --> Stalled : report idle", reporting.to_vec(), Some(r(1005, ReportState::Idle)), (1001, 1006), "Running", "Stalled"),
        ("YourTurn --> Running : claude's-move line [alive]", vec![l(1000, Reply)], Some(l(1010, Prompt)), (1001, 1011), "Read", "Running"),
        ("YourTurn --> Running : hook Prompted [alive]", vec![l(1000, Reply)], Some(h(1010, Prompted)), (1001, 1011), "Read", "Running"),
        ("YourTurn --> Running : hook Answered [alive]", vec![l(1000, Question)], Some(h(1010, Answered)), (1001, 1011), "Read", "Running"),
        ("YourTurn --> Running : report working", vec![Input::Spawned { at: 990 }, l(1000, Reply)], Some(r(1010, ReportState::Working)), (1001, 1011), "Read", "Running"),
        ("Stalled --> Running : claude's-move line [alive]", vec![l(1000, Prompt)], Some(l(1300, Continues)), (1200, 1301), "Stalled", "Running"),
        ("Stalled --> Running : hook Prompted [alive]", vec![l(1000, Prompt)], Some(h(1300, Prompted)), (1200, 1301), "Stalled", "Running"),
        ("Stalled --> Running : report working", vec![Input::Spawned { at: 990 }, l(1000, Prompt), r(1001, ReportState::Idle)], Some(r(1010, ReportState::Working)), (1002, 1011), "Stalled", "Running"),
        ("Stalled --> YourTurn : turn-ending line", vec![l(1000, Prompt)], Some(l(1300, Reply)), (1200, 1301), "Stalled", "Read"),
        ("Running --> Stalled : terminal Exited", hosted_running.to_vec(), Some(Input::Exited { at: 1003 }), (1002, 1004), "Running", "Stalled"),
        ("YourTurn --> Stalled : terminal Exited [Claude's move]", vec![Input::Spawned { at: 990 }, l(1000, Prompt)], Some(Input::Exited { at: 1012 }), (1011, 1013), "Read", "Stalled"),
        ("Running --> YourTurn : hook Asked (a second card in the turn)", vec![h(1000, Prompted), l(1000, Prompt), h(1005, Asked), l(1010, ToolResult)], Some(h(1015, Asked)), (1011, 1016), "Running", "Read"),
        ("[*] --> Unread : since after the last view", vec![Input::Viewed { at: 900 }], Some(l(1000, Reply)), (950, 1001), "Empty", "Unread"),
        ("[*] --> Read : otherwise, or never opened", vec![], Some(l(1000, Reply)), (950, 1001), "Empty", "Read"),
        ("Unread --> Read : Viewed up to seen_at", vec![Input::Viewed { at: 900 }, l(1000, Reply)], Some(Input::Viewed { at: 1000 }), (1001, 1001), "Unread", "Read"),
        ("Read --> Unread : a newer wait", vec![Input::Viewed { at: 1000 }, l(1000, Reply)], Some(h(1010, Stopped)), (1001, 1011), "Read", "Unread"),
    ];
    for (arrow, before, input, (t0, t1), from, to) in arrows {
        let s = run(&before);
        assert_eq!(shown(&s, t0), from, "{arrow}: from");
        let s = input.map_or(s, |i| step(s, &i));
        assert_eq!(shown(&s, t1), to, "{arrow}: to");
    }
    assert_eq!(shown(&SessionState::default(), 0), "Empty", "[*] --> Empty");
}

// ---- Property tests ----

mod props {
    use super::*;
    use proptest::prelude::*;

    /// Which source an input comes from. Each keeps its own order in the real app.
    fn source(i: &Input) -> u8 {
        match i {
            Input::Line { .. } => 0,
            Input::Hook { .. } => 1,
            Input::Report { .. }
            | Input::Spawned { .. }
            | Input::Output { .. }
            | Input::InterruptKey { .. }
            | Input::Exited { .. } => 2,
            Input::Viewed { .. } => 3,
        }
    }

    fn any_line() -> impl Strategy<Value = Line> {
        prop_oneof![
            Just(Line::Prompt),
            Just(Line::ToolResult),
            Just(Line::Continues),
            Just(Line::Question),
            Just(Line::Reply),
            Just(Line::Interrupt),
            Just(Line::ApiError),
            Just(Line::Sidechain),
        ]
    }

    fn any_signal() -> impl Strategy<Value = HookSignal> {
        prop_oneof![
            Just(HookSignal::Prompted),
            Just(HookSignal::Asked),
            Just(HookSignal::Answered),
            Just(HookSignal::Stopped),
            Just(HookSignal::Reset),
        ]
    }

    fn any_report() -> impl Strategy<Value = Option<ReportState>> {
        prop_oneof![
            Just(None),
            Just(Some(ReportState::Working)),
            Just(Some(ReportState::Blocked)),
            Just(Some(ReportState::Done)),
            Just(Some(ReportState::Idle)),
            Just(Some(ReportState::Error)),
        ]
    }

    /// An input without its time: (kind, how far back a view reaches).
    #[derive(Clone, Debug)]
    enum Kind {
        Line(Line),
        Hook(HookSignal),
        Report(Option<ReportState>),
        Spawned,
        Output,
        InterruptKey,
        Exited,
        Viewed(i64),
    }

    fn any_kind() -> impl Strategy<Value = Kind> {
        prop_oneof![
            4 => any_line().prop_map(Kind::Line),
            3 => any_signal().prop_map(Kind::Hook),
            1 => any_report().prop_map(Kind::Report),
            1 => Just(Kind::Spawned),
            3 => Just(Kind::Output),
            1 => Just(Kind::InterruptKey),
            1 => Just(Kind::Exited),
            2 => (0i64..60).prop_map(Kind::Viewed),
        ]
    }

    /// A timeline: gaps of 0 (same-second ties) up to past every threshold.
    fn timeline() -> impl Strategy<Value = Vec<Input>> {
        let gap = prop_oneof![4 => 0i64..5, 3 => 5i64..30, 1 => 30i64..400];
        prop::collection::vec((gap, any_kind()), 1..40).prop_map(|steps| {
            let mut t = 1_000_000;
            steps
                .into_iter()
                .map(|(gap, kind)| {
                    t += gap;
                    match kind {
                        Kind::Line(line) => Input::Line { at: t, line },
                        Kind::Hook(signal) => Input::Hook { at: t, signal },
                        Kind::Report(state) => Input::Report { at: t, state },
                        Kind::Spawned => Input::Spawned { at: t },
                        Kind::Output => Input::Output { at: t },
                        Kind::InterruptKey => Input::InterruptKey { at: t },
                        Kind::Exited => Input::Exited { at: t },
                        Kind::Viewed(back) => Input::Viewed { at: t - back },
                    }
                })
                .collect()
        })
    }

    /// Times to read the state at, after the newest input: at once, inside and past each timer.
    const LATER: [i64; 5] = [0, 3, BUSY_QUIET_SECS + 1, 60, RUNNING_STALE_SECS + 1];

    /// Every prefix of `inputs` as (state, the input that produced it, its time).
    fn prefixes(inputs: &[Input]) -> Vec<(SessionState, Input)> {
        let mut s = SessionState::default();
        inputs
            .iter()
            .map(|i| {
                s = step(s, i);
                (s, *i)
            })
            .collect()
    }

    /// Whether claude's own report decides: it outranks every other source.
    fn report_in_force(s: &SessionState) -> bool {
        s.report.is_some() && s.terminal.is_some()
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 4000, ..ProptestConfig::default() })]

        /// Exactly one status at any time, and the indicator is that status's.
        #[test]
        fn exactly_one_status(inputs in timeline()) {
            for (s, last) in prefixes(&inputs) {
                for later in LATER {
                    let v = verdict(&s, last.at() + later);
                    prop_assert_eq!(v.indicator, v.status.indicator());
                    prop_assert_eq!(v.status == Status::Empty, s.file == FileTurn::Empty && s.terminal.is_none());
                    if let Status::YourTurn { since, unread } = v.status {
                        prop_assert_eq!(unread, s.viewed.is_some_and(|w| since > w));
                    }
                }
            }
        }

        /// A session never opened in ccm is never unread.
        #[test]
        fn never_opened_is_never_unread(inputs in timeline()) {
            for (s, last) in prefixes(&inputs) {
                if s.viewed.is_none() {
                    for later in LATER {
                        prop_assert_ne!(ind(&s, last.at() + later), Indicator::Unread);
                    }
                }
            }
        }

        /// Viewing up to `seen_at` always makes the session read; viewing changes nothing else.
        #[test]
        fn marking_read_always_works(inputs in timeline(), extra in 0i64..400) {
            for (s, last) in prefixes(&inputs) {
                let now = last.at() + extra;
                let v = verdict(&s, now);
                let seen = step(s, &Input::Viewed { at: v.seen_at });
                let after = verdict(&seen, now);
                prop_assert_ne!(after.indicator, Indicator::Unread);
                let read = |st: Status| match st {
                    Status::YourTurn { since, .. } => Status::YourTurn { since, unread: false },
                    other => other,
                };
                prop_assert_eq!(read(after.status), read(v.status));
                prop_assert_eq!(after.awaiting_input, v.awaiting_input);
            }
        }

        /// A reply, a question, an interrupt or an API error ends the turn: once it is the newest
        /// word from any source but the user's view, the session is the user's from that line on.
        #[test]
        fn a_turn_ending_line_ends_the_turn(inputs in timeline(), extra in 0i64..400) {
            for (s, last) in prefixes(&inputs) {
                let Input::Line { at, line } = last else { continue };
                if !line.hands_turn_to_user() || report_in_force(&s) || s.hook.is_some_and(|h| h.last >= at) {
                    continue;
                }
                let status = verdict(&s, at + extra).status;
                prop_assert!(matches!(status, Status::YourTurn { since, .. } if since == at), "{status:?}");
            }
        }

        /// Esc in ccm's terminal while claude has the move ends the turn at the keystroke.
        #[test]
        fn an_esc_ends_the_turn(inputs in timeline(), extra in 0i64..400) {
            for (s, last) in prefixes(&inputs) {
                let Input::InterruptKey { at } = last else { continue };
                let FileTurn::Claude { at: line_at } = s.file else { continue };
                if s.terminal.is_none() || report_in_force(&s) || line_at >= at || s.hook.is_some_and(|h| h.last >= at) {
                    continue;
                }
                let status = verdict(&s, at + extra).status;
                prop_assert!(matches!(status, Status::YourTurn { since, .. } if since == at), "{status:?}");
            }
        }

        /// Once claude's prompt hook has fired, any number of the turn's own lines and any silence
        /// keep a hosted session running until something ends the turn.
        #[test]
        fn a_hosted_turn_runs_however_long_its_tools_take(inputs in timeline(), extra in 0i64..100_000) {
            for (s, last) in prefixes(&inputs) {
                let (Some(h), Some(t), FileTurn::Claude { at }) = (s.hook, s.terminal, s.file) else { continue };
                if h.phase != HookPhase::Running || report_in_force(&s) || t.interrupt_at > at {
                    continue;
                }
                prop_assert_eq!(ind(&s, last.at() + extra), Indicator::Running);
            }
        }

        /// Nothing stays running without evidence: unhosted, a turn decays with its last sign of
        /// life; hosted, without a hook or report saying so, with the terminal's last burst.
        #[test]
        fn running_needs_a_sign_of_life(inputs in timeline()) {
            let mut newest = 0;
            for (s, last) in prefixes(&inputs) {
                if !matches!(last, Input::Viewed { .. }) {
                    newest = newest.max(last.at());
                }
                if s.terminal.is_none() {
                    prop_assert_ne!(ind(&s, newest + RUNNING_STALE_SECS), Indicator::Running);
                }
                if let Some(t) = s.terminal {
                    if !report_in_force(&s) && s.hook.is_none_or(|h| h.phase != HookPhase::Running) {
                        let quiet = t.busy_at.max(last.at()) + BUSY_QUIET_SECS;
                        prop_assert_ne!(ind(&s, quiet), Indicator::Running);
                    }
                }
            }
        }

        /// A question, plan or permission card the hooks just reported is the user's turn, unless
        /// claude's own report says otherwise or the file has moved on since.
        #[test]
        fn a_card_the_hooks_report_is_the_users_turn(inputs in timeline(), extra in 0i64..400) {
            for (s, last) in prefixes(&inputs) {
                let Input::Hook { at, signal: HookSignal::Asked } = last else { continue };
                if report_in_force(&s) || (s.file == FileTurn::Empty && s.terminal.is_none()) || s.file.last_at().is_some_and(|l| l > at) {
                    continue;
                }
                let status = verdict(&s, at + extra).status;
                prop_assert!(matches!(status, Status::YourTurn { .. }), "{status:?}");
            }
        }

        /// Once ccm's terminal for a session exits, nothing older than the exit shows claude working.
        #[test]
        fn an_exited_terminal_is_not_running(inputs in timeline(), extra in 0i64..400) {
            let mut exited: Option<i64> = None;
            for (s, last) in prefixes(&inputs) {
                match last {
                    Input::Exited { at } => exited = Some(at),
                    Input::Spawned { .. } => exited = None,
                    Input::Line { at, .. } | Input::Hook { at, .. } if exited.is_some_and(|e| at > e) => exited = None,
                    _ => {}
                }
                if let Some(e) = exited {
                    prop_assert_ne!(ind(&s, last.at().max(e) + extra), Indicator::Running);
                }
            }
        }

        /// The state depends only on each source's own order, which is what lets the app keep
        /// each region where its source lives and assemble them each tick.
        #[test]
        fn sources_interleave_freely(inputs in timeline()) {
            let mut by_source = inputs.clone();
            by_source.sort_by_key(source);
            prop_assert_eq!(run(&inputs), run(&by_source));
        }
    }
}


// ---- The file region, read three ways ----

mod file_fold {
    use claude_code_manager_core::session::parse::{last_activity, parse_file};
    use claude_code_manager_core::session::status::{FileTurn, Line};
    use claude_code_manager_core::session::summary::summarize;
    use proptest::prelude::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::SystemTime;

    /// Every line shape the corpus carries, by the user/assistant/other fields that classify it.
    const SHAPES: &[&str] = &[
        r#""type":"user","message":{"role":"user","content":"do the thing"}"#,
        r#""type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}"#,
        r#""type":"user","interruptedMessageId":"m","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}"#,
        r#""type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}"#,
        r#""type":"user","message":{"role":"user","content":"why did [Request interrupted by user] appear?"}"#,
        r#""type":"user","isMeta":true,"message":{"role":"user","content":"<local-command-caveat>x</local-command-caveat>"}"#,
        r#""type":"user","isSidechain":true,"message":{"role":"user","content":"subagent prompt"}"#,
        r#""type":"user","message":{"role":"user","content":"<task-notification>\n<status>completed</status>\n</task-notification>"}"#,
        r#""type":"assistant","message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"done"}]}"#,
        r#""type":"assistant","message":{"role":"assistant","stop_reason":"stop_sequence","content":[{"type":"text","text":"done"}]}"#,
        r#""type":"assistant","message":{"role":"assistant","stop_reason":"max_tokens","content":[{"type":"text","text":"done"}]}"#,
        r#""type":"assistant","message":{"role":"assistant","stop_reason":"refusal","content":[{"type":"text","text":"no"}]}"#,
        r#""type":"assistant","message":{"role":"assistant","stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{}}]}"#,
        r#""type":"assistant","message":{"role":"assistant","stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"AskUserQuestion","input":{}}]}"#,
        r#""type":"assistant","message":{"role":"assistant","stop_reason":"pause_turn","content":[{"type":"text","text":"…"}]}"#,
        r#""type":"assistant","message":{"role":"assistant","content":[{"type":"thinking","thinking":""}]}"#,
        r#""type":"assistant","message":{"role":"assistant","model":"<synthetic>","stop_reason":"stop_sequence","content":[{"type":"text","text":"(no content)"}]}"#,
        r#""type":"assistant","isApiErrorMessage":true,"message":{"role":"assistant","model":"<synthetic>","stop_reason":"stop_sequence","content":[{"type":"text","text":"Prompt is too long"}]}"#,
        r#""type":"assistant","isSidechain":true,"message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"subagent done"}]}"#,
        r#""type":"system","subtype":"compact_boundary","content":"""#,
        r#""type":"custom-title","customTitle":"renamed""#,
        r#""type":"summary","summary":"s""#,
    ];

    /// One line: a shape, its seconds since the start, and whether it carries a timestamp.
    fn render(i: usize, shape: usize, secs: i64, stamped: bool) -> String {
        let ts = if stamped {
            let t = chrono::DateTime::from_timestamp(1_790_000_000 + secs, 0).unwrap();
            format!(r#""timestamp":"{}","#, t.format("%Y-%m-%dT%H:%M:%S%.3fZ"))
        } else {
            String::new()
        };
        format!(r#"{{"uuid":"00000000-0000-0000-0000-{i:012}",{ts}{}}}"#, SHAPES[shape])
    }

    static N: AtomicUsize = AtomicUsize::new(0);

    pub fn agree(lines: &[(usize, i64, bool)]) -> Result<(), TestCaseError> {
        let mut secs = 0;
        let body: String = lines
            .iter()
            .enumerate()
            .map(|(i, &(shape, gap, stamped))| {
                secs += gap;
                render(i, shape, secs, stamped) + "\n"
            })
            .collect();
        let path = std::env::temp_dir().join(format!(
            "ccm-status-fold-{}-{}.jsonl",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, &body).unwrap();
        let probe = last_activity(&path);
        let events = parse_file(&path).unwrap().events;
        std::fs::remove_file(&path).ok();

        let full = summarize(&events, uuid::Uuid::nil(), path.clone(), "p".into(), SystemTime::UNIX_EPOCH);
        let mut file = FileTurn::Empty;
        let mut newest = None;
        for ev in &events {
            if let (Some(line), Some(ts)) = (Line::of(ev), ev.timestamp()) {
                file = file.step(line, ts.timestamp());
                newest = Some(ts);
            }
        }
        let machine = newest.map(|ts| (ts, file.awaiting()));
        prop_assert_eq!(probe, machine, "tail probe vs machine:\n{}", body);
        prop_assert_eq!(
            (full.last_event_at, full.awaiting_input),
            (newest.map(SystemTime::from), file.awaiting()),
            "full parse vs machine:\n{}",
            body
        );
        Ok(())
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 2000, ..ProptestConfig::default() })]

        /// The cheap tail probe and the full parse report the same newest turn and owner, and
        /// both equal the machine's file region.
        #[test]
        fn the_tail_probe_and_the_full_parse_agree(
            lines in prop::collection::vec((0..SHAPES.len(), 0i64..90, prop::bool::weighted(0.85)), 0..25)
        ) {
            agree(&lines)?;
        }
    }
}
