//! Every deadline on virtual time: quiet warnings, background work against `--idle` and the reaper, the idle TTL, a
//! stop's escalation, a handshake that never comes, the daemon's idle exit and UI attachments.

use ccm_domain::SessionId;
use ccm_domain::backend::chat::ChatCommand;
use ccm_domain::backend::request::RequestSource;
use ccm_domain::session::Provider;

use super::super::{Effect, Fact, HostCmd, Input, Outcome, UiChat};
use super::{MIN, Rig, choose, exit, question, send};
use crate::protocol::{Request, Response, SendAction, State, Wake, code};

#[test]
fn a_quiet_turn_warns_once_per_interval_and_a_reissued_wait_never_busy_loops() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    let w = r.wait(&[&s], |_| {});
    assert_eq!(
        r.m.next_deadline(),
        Some(5 * MIN),
        "the quiet warning is the next deadline"
    );
    r.advance(5 * MIN - 1);
    assert_eq!(r.report(w), None);
    r.advance(1);
    let report = r.report(w).unwrap();
    assert_eq!(
        (
            report.code,
            report.sessions[0].wake,
            report.sessions[0].silent_ms
        ),
        (code::QUIET, Wake::Quiet, Some(5 * MIN))
    );

    let again = r.wait(&[&s], |_| {});
    assert_eq!(
        r.report(again),
        None,
        "re-issued at once, it does not fire again"
    );
    assert_eq!(
        r.m.next_deadline(),
        Some(10 * MIN),
        "the next warning is a whole interval after the last"
    );
    r.advance(2 * MIN);
    r.fact(
        &s,
        Fact::Tool {
            name: "Bash".into(),
        },
    );
    r.advance(3 * MIN + 1);
    assert_eq!(
        r.report(again),
        None,
        "the wire spoke: silence counts from there"
    );
    r.advance(2 * MIN);
    assert_eq!(r.wakes(again), Some((code::QUIET, vec![Wake::Quiet])));
    let short = r.wait(&[&s], |w| w.quiet_ms = Some(1000));
    r.advance(1000);
    assert_eq!(
        r.wakes(short),
        Some((code::QUIET, vec![Wake::Quiet])),
        "--quiet sets the interval"
    );
    assert_eq!(
        r.state(&s),
        State::Running,
        "a warning never stops or continues the turn"
    );
}

#[test]
fn background_work_wakes_a_plain_wait_holds_an_idle_one_and_is_never_reaped() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    r.fact(&s, Fact::Background(2));
    let idle = r.wait(&[&s], |w| w.idle = true);
    r.ended(&s, "started the build in the background");
    assert_eq!(r.state(&s), State::BackgroundWork);
    let plain = r.wait(&[&s], |_| {});
    let report = r.report(plain).unwrap();
    assert_eq!(
        (report.code, report.sessions[0].background),
        (code::DONE, 2),
        "the turn ended; its commands are reported"
    );
    assert_eq!(
        r.report(idle),
        None,
        "--idle waits for the background work too"
    );
    r.advance(60 * MIN);
    assert_eq!(
        r.closes(&s),
        0,
        "background work is exempt from the idle TTL"
    );
    r.fact(&s, Fact::Background(0));
    assert_eq!(
        (r.state(&s), r.wakes(idle)),
        (State::Idle, Some((code::DONE, vec![Wake::Done])))
    );
    r.advance(30 * MIN);
    assert_eq!(
        r.closes(&s),
        1,
        "idle once the work ended, then reaped after the TTL"
    );
}

#[test]
fn background_work_reported_after_failure_holds_the_host_and_idle_wait() {
    check_failed_background(false);
}

#[test]
fn background_work_in_progress_at_failure_holds_the_host_and_idle_wait() {
    check_failed_background(true);
}

fn check_failed_background(already_running: bool) {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Agy, None);
    if already_running {
        r.fact(&s, Fact::Background(1));
    }
    end_turn(&mut r, &s, false);
    if !already_running {
        assert_eq!(r.state(&s), State::Failed);
        r.fact(&s, Fact::Background(1));
    }
    assert_eq!(r.state(&s), State::BackgroundWork);
    let plain = r.wait(&[&s], |_| {});
    let idle = r.wait(&[&s], |w| w.idle = true);
    assert_eq!(r.wakes(plain), Some((code::FAILED, vec![Wake::Failed])));
    assert_eq!(
        r.report(plain).unwrap().sessions[0].failure.as_deref(),
        Some("rate limited")
    );
    r.fact(&s, Fact::Waiting(1));
    let queued = r.wait(&[&s], |_| {});
    assert_eq!(
        r.wakes(queued),
        r.wakes(plain),
        "a queued prompt must not hide failure"
    );
    r.fact(&s, Fact::Waiting(0));
    assert_eq!(r.m.session(&s).unwrap().reap_at(30 * MIN), None);
    r.advance(60 * MIN);
    assert_eq!(r.closes(&s), 0);
    assert_eq!(r.report(idle), None);

    r.fact(&s, Fact::Background(0));
    assert_eq!(r.state(&s), State::Failed);
    assert_eq!(r.wakes(idle), Some((code::FAILED, vec![Wake::Failed])));
    assert_eq!(
        r.report(idle).unwrap().sessions[0].failure.as_deref(),
        Some("rate limited")
    );
    assert_eq!(
        r.recovered().pop().unwrap().failure.as_deref(),
        Some("rate limited")
    );
    r.advance(30 * MIN);
    assert_eq!(r.closes(&s), 1);
}

#[test]
fn background_activity_cannot_revive_a_crashed_host() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Agy, None);
    r.fact(&s, exit(false));
    r.fact(&s, Fact::Background(1));
    assert!(!r.m.session(&s).unwrap().warm());
    let idle = r.wait(&[&s], |w| w.idle = true);
    assert_eq!(r.wakes(idle), Some((code::FAILED, vec![Wake::HostDied])));
}

#[test]
fn detached_agy_card_restores_the_turn_outcome() {
    check_detached_card(false, State::Idle, Wake::Done);
    check_detached_card(false, State::Failed, Wake::Failed);
}

#[test]
fn detached_agy_card_keeps_idle_wait_parked_until_background_work_ends() {
    check_detached_card(true, State::Idle, Wake::Done);
    check_detached_card(true, State::Failed, Wake::Failed);
}

#[test]
fn closing_an_open_detached_card_preserves_the_failed_turn() {
    let (mut r, s) = open_detached_card(true, false);
    r.request(Request::Close {
        sessions: vec![s.clone()],
        all: false,
    });
    r.fact(&s, exit(true));
    assert_eq!(r.state(&s), State::Cold);
    let wait = r.wait(&[&s], |_| {});
    assert_eq!(r.wakes(wait), Some((code::FAILED, vec![Wake::Failed])));
    let report = r.report(wait).unwrap();
    assert_eq!(report.sessions[0].failure.as_deref(), Some("rate limited"));
    assert_eq!(
        r.recovered().pop().unwrap().failure,
        report.sessions[0].failure
    );
}

#[test]
fn closing_a_new_turn_behind_a_detached_card_does_not_recover_an_old_failure() {
    let (mut r, s) = open_detached_card(true, false);
    r.request(send(&s, "retry", false));
    assert_eq!(r.state(&s), State::AwaitingInput);
    r.fact(&s, exit(true));
    let wait = r.wait(&[&s], |_| {});
    assert_eq!(r.wakes(wait), Some((code::DONE, vec![Wake::Done])));
    assert_eq!(r.recovered().pop().unwrap().failure, None);
}

#[test]
fn a_success_behind_a_detached_card_clears_the_failure_even_without_running() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Agy, None);
    r.fact(
        &s,
        Fact::TurnEnded {
            ok: false,
            interrupted: false,
            text: None,
        },
    );
    open_ask(&mut r, &s);
    check_success_after_failure(r, &s);
}

#[test]
fn a_host_started_turn_behind_a_detached_card_clears_the_failure_at_start() {
    let (mut r, s) = open_detached_card(false, false);
    r.fact(&s, Fact::Running);
    assert_eq!(r.state(&s), State::AwaitingInput);
    assert_eq!(r.m.session(&s).unwrap().outcome, Outcome::None);
    assert_eq!(r.recovered()[0].failure, None);
    check_success_after_failure(r, &s);
}

#[test]
fn a_success_behind_a_detached_card_drops_the_previous_failure_message() {
    let (r, s) = open_detached_card(false, false);
    check_success_after_failure(r, &s);
}

fn check_success_after_failure(mut r: Rig, s: &str) {
    end_turn(&mut r, s, true);
    assert_eq!(r.state(s), State::AwaitingInput);
    r.fact(s, exit(true));
    let mut restarted = Rig::new();
    restarted.input(Input::Recovered(r.recovered()));
    for rig in [&mut r, &mut restarted] {
        let wait = rig.wait(&[s], |_| {});
        assert_eq!(rig.wakes(wait), Some((code::DONE, vec![Wake::Done])));
        assert_eq!(rig.report(wait).unwrap().sessions[0].failure, None);
    }
}

#[test]
fn stopping_background_work_after_a_detached_agy_card_preserves_failure() {
    let (mut r, s) = answer_detached_card(true, false);
    let idle = r.wait(&[&s], |w| w.idle = true);
    r.request(Request::Stop { session: s.clone() });
    assert_eq!(r.state(&s), State::Failed);
    assert_eq!(r.wakes(idle), Some((code::FAILED, vec![Wake::Failed])));
}

#[test]
fn sending_on_an_open_detached_agy_card_waits_for_the_new_turn() {
    for ok in [true, false] {
        let (mut r, s) = open_detached_card(true, ok);
        let sent = r.request(send(&s, "next", false));
        assert_eq!(
            r.replies(sent),
            [Response::Sent {
                session: s.clone(),
                action: SendAction::Started,
            }]
        );
        r.fact(&s, Fact::Running);
        assert_eq!(r.state(&s), State::AwaitingInput);
        r.fact(&s, Fact::Background(0));
        card_gone(&mut r, &s);
        assert_eq!(
            r.state(&s),
            State::Running,
            "the card belongs to detached work, the new turn is still open"
        );
        assert_eq!(r.m.session(&s).unwrap().reap_at(30 * MIN), None);

        let plain = r.wait(&[&s], |_| {});
        let idle = r.wait(&[&s], |w| w.idle = true);
        assert_eq!(r.report(plain), None);
        assert_eq!(r.report(idle), None);
        r.ended(&s, "finished");
        for waiter in [plain, idle] {
            assert_eq!(r.wakes(waiter), Some((code::DONE, vec![Wake::Done])));
        }
    }
}

#[test]
fn only_detached_cards_remain_answerable_when_another_turn_ends() {
    for (ok, state, wake) in [
        (true, State::Idle, Wake::Done),
        (false, State::Failed, Wake::Failed),
    ] {
        let (mut r, s) = open_detached_card(false, !ok);
        r.request(send(&s, "next", false));
        r.fact(&s, Fact::Running);
        let mut scoped = question("turn");
        scoped.source = RequestSource::AgyInteraction;
        r.fact(&s, Fact::Card(scoped));
        end_turn(&mut r, &s, ok);

        assert_eq!(r.state(&s), State::AwaitingInput);
        let pending = r.wait(&[&s], |w| w.idle = true);
        assert_eq!(r.wakes(pending), Some((code::INPUT, vec![Wake::Question])));
        assert_eq!(r.m.session(&s).unwrap().cards.len(), 1);
        answer_card(&mut r, &s);
        assert_eq!(r.state(&s), state);
        let wait = r.wait(&[&s], |_| {});
        assert_eq!(r.wakes(wait), Some((wake.code(), vec![wake])));
    }
}

#[test]
fn stopping_on_an_open_detached_agy_card_settles_when_the_card_is_cancelled() {
    for (ok, state, wake) in [
        (true, State::Idle, Wake::Done),
        (false, State::Failed, Wake::Failed),
    ] {
        let (mut r, s) = open_detached_card(true, ok);
        r.request(Request::Stop { session: s.clone() });
        assert_eq!(r.m.next_deadline(), Some(10_000));
        card_gone(&mut r, &s);

        assert_eq!(
            r.state(&s),
            state,
            "a cancelled detached card ends the stopped background work"
        );
        let idle = r.wait(&[&s], |w| w.idle = true);
        assert_eq!(r.wakes(idle), Some((wake.code(), vec![wake])));
        assert_eq!(r.report(idle).unwrap().sessions[0].background, 0);
        assert_eq!(r.m.next_deadline(), Some(30 * MIN));
        r.advance(30 * MIN);
        assert_eq!(r.closes(&s), 1, "the idle TTL can reap the host");
    }
}

fn end_turn(r: &mut Rig, s: &str, ok: bool) {
    if !ok {
        r.fact(
            s,
            Fact::Failure {
                message: "rate limited".into(),
            },
        );
    }
    r.fact(
        s,
        Fact::TurnEnded {
            ok,
            interrupted: false,
            text: None,
        },
    );
}

fn open_detached_card(background: bool, ok: bool) -> (Rig, String) {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Agy, None);
    end_turn(&mut r, &s, ok);
    open_ask(&mut r, &s);
    let ask = r.wait(&[&s], |_| {});
    assert_eq!(r.wakes(ask), Some((code::INPUT, vec![Wake::Question])));
    if background {
        r.fact(&s, Fact::Background(1));
    }
    (r, s)
}

fn open_ask(r: &mut Rig, s: &str) {
    let mut card = question("q");
    card.source = RequestSource::AgyInteraction;
    card.detached = true;
    r.fact(s, Fact::Card(card));
}

fn card_gone(r: &mut Rig, s: &str) {
    r.fact(
        s,
        Fact::CardGone {
            request: "q".into(),
        },
    );
}

fn answer_detached_card(background: bool, ok: bool) -> (Rig, String) {
    let (mut r, s) = open_detached_card(background, ok);
    answer_card(&mut r, &s);
    (r, s)
}

fn answer_card(r: &mut Rig, s: &str) {
    let answer = r.request(Request::Answer {
        session: s.into(),
        request: "0-q".into(),
        answer: choose(&["1"]),
    });
    assert!(matches!(
        r.replies(answer).as_slice(),
        [Response::Answered { .. }]
    ));
    card_gone(r, s);
}

fn check_detached_card(background: bool, settled: State, wake: Wake) {
    let (mut r, s) = answer_detached_card(background, wake == Wake::Done);
    let plain = r.wait(&[&s], |_| {});
    let idle = r.wait(&[&s], |w| w.idle = true);
    let expected = Some((wake.code(), vec![wake]));
    assert_eq!(
        r.wakes(plain),
        expected,
        "a detached answer has no further TurnEnded"
    );
    if background {
        assert_eq!(r.state(&s), State::BackgroundWork);
        r.advance(5 * MIN);
        assert_eq!(r.report(idle), None, "no running turn can go quiet");
        r.fact(&s, Fact::Background(0));
    }
    assert_eq!(r.state(&s), settled);
    assert_eq!(r.wakes(idle), expected);
    let recovered = r.recovered().pop().unwrap();
    assert_eq!(recovered.last, settled);
    assert_eq!(
        recovered.failure.as_deref(),
        (wake == Wake::Failed).then_some("rate limited")
    );
}

#[test]
fn background_work_that_starts_a_turn_runs_it() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Agy, None);
    r.fact(&s, Fact::Background(1));
    r.ended(&s, "waiting on the job");
    r.fact(&s, Fact::Running);
    assert_eq!(
        r.state(&s),
        State::Running,
        "BackgroundWork → Running on the CLI's own turn"
    );
}

#[test]
fn an_idle_host_is_reaped_after_thirty_minutes_and_resumes_cold_on_the_next_send() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Codex, None);
    r.advance(3 * MIN);
    r.ended(&s, "ok");
    assert_eq!(r.m.next_deadline(), Some(33 * MIN));
    r.advance(30 * MIN - 1);
    assert_eq!(r.closes(&s), 0);
    r.advance(1);
    assert_eq!(r.closes(&s), 1);
    r.fact(&s, exit(true));
    assert_eq!(r.state(&s), State::Cold);
    let sent = r.request(send(&s, "later", false));
    assert!(matches!(
        r.replies(sent).as_slice(),
        [Response::Sent {
            action: SendAction::Resumed,
            ..
        }]
    ));
}

#[test]
fn the_daemon_exits_a_minute_after_its_last_host_and_never_while_one_is_warm() {
    let mut r = Rig::new();
    r.advance(MIN - 1);
    assert_eq!(r.exits(), 0);
    let s = r.spawned(Provider::Claude, None);
    r.advance(30 * MIN);
    assert_eq!(r.exits(), 0, "a running host keeps the daemon");
    r.ended(&s, "ok");
    r.advance(30 * MIN);
    r.fact(&s, exit(true));
    r.advance(MIN - 1);
    assert_eq!(r.exits(), 0);
    r.advance(1);
    assert_eq!(r.exits(), 1);
    assert!(r.m.exited() && r.m.next_deadline().is_none());
    r.advance(MIN);
    assert_eq!(r.exits(), 1, "it exits once");
}

/// A session whose turn ended with `tasks` running on.
fn with_work(tasks: &[&str]) -> (Rig, String) {
    let mut r = Rig::new();
    let s = r.spawned(Provider::OpenCode, Some("ses_a"));
    working(&mut r, &s, tasks);
    r.ended(&s, "started them");
    assert_eq!(r.state(&s), State::BackgroundWork);
    (r, s)
}

/// What the host says as the tasks that run change.
fn working(r: &mut Rig, s: &str, tasks: &[&str]) {
    r.fact(s, Fact::Tasks(tasks.iter().map(|t| (*t).into()).collect()));
    r.fact(s, Fact::Background(tasks.len().try_into().unwrap()));
}

/// The tasks ended since `from`, and how many Stops the CLI was sent.
fn stopped(r: &Rig, from: usize) -> (Vec<&str>, usize) {
    let commands = r.effects[from..].iter();
    let tasks = commands.clone().filter_map(|e| match e {
        Effect::Host(HostCmd::StopTask { task, .. }) => Some(task.as_str()),
        _ => None,
    });
    let stops = commands.filter(|e| matches!(e, Effect::Host(HostCmd::Stop { .. })));
    (tasks.collect(), stops.count())
}

#[test]
fn a_stop_between_turns_ends_the_work_and_the_turn_that_its_end_wakes() {
    let (mut r, s) = with_work(&["shell", "subagent"]);
    let from = r.effects.len();
    r.request(Request::Stop { session: s.clone() });
    assert_eq!(stopped(&r, from), (vec!["shell", "subagent"], 0));
    let idle = r.wait(&[&s], |w| w.idle = true);
    assert_eq!((r.state(&s), r.report(idle)), (State::BackgroundWork, None));

    working(&mut r, &s, &["subagent"]);
    assert_eq!(r.m.next_deadline(), Some(10_000), "one still runs");
    r.fact(&s, Fact::Running);
    working(&mut r, &s, &[]);
    r.fact(&s, Fact::Running);
    assert_eq!(stopped(&r, from).1, 1, "the CLI tells the model of it");
    assert_eq!(r.report(idle), None);
    stopped_turn(&mut r, &s);
    assert_eq!(r.wakes(idle), Some((code::DONE, vec![Wake::Done])));
    r.advance(20_000);
    assert_eq!((r.state(&s), r.closes(&s)), (State::Idle, 0));
    r.fact(&s, Fact::Running);
    assert_eq!(stopped(&r, from).1, 1, "the Stop is over");
}

#[test]
fn work_that_a_stop_does_not_end_ends_the_host_after_the_grace() {
    let (mut r, s) = with_work(&["a", "b"]);
    r.request(Request::Stop { session: s.clone() });
    working(&mut r, &s, &["b"]);
    r.advance(9_999);
    assert_eq!((r.state(&s), r.closes(&s)), (State::BackgroundWork, 0));
    r.advance(1);
    assert_eq!(r.closes(&s), 1);
    r.fact(&s, exit(true));
    assert_eq!(r.m.session(&s).unwrap().tasks, Vec::<String>::new());
}

/// The turn's own end settles its Stop.
#[test]
fn a_stop_of_a_turn_leaves_its_background_work() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::OpenCode, Some("ses_a"));
    working(&mut r, &s, &["a"]);
    let from = r.effects.len();
    r.request(Request::Stop { session: s.clone() });
    assert_eq!(stopped(&r, from), (vec![], 1));
    stopped_turn(&mut r, &s);
    r.advance(20_000);
    assert_eq!((r.state(&s), r.closes(&s)), (State::BackgroundWork, 0));
}

fn stopped_turn(r: &mut Rig, s: &str) {
    let end = Fact::TurnEnded {
        ok: true,
        interrupted: true,
        text: None,
    };
    r.fact(s, end);
}

/// The host lists a task just before it counts it.
#[test]
fn a_stop_of_an_idle_session_stops_nothing() {
    let (mut r, s) = with_work(&["a"]);
    working(&mut r, &s, &[]);
    r.fact(&s, Fact::Tasks(vec!["b".into()]));
    let from = r.effects.len();
    let conn = r.request(Request::Stop { session: s.clone() });
    assert!(matches!(
        r.replies(conn).as_slice(),
        [Response::Stopped {
            interrupted: false,
            ..
        }]
    ));
    assert_eq!(stopped(&r, from), (vec![], 0));
    assert_eq!(r.m.session(&s).unwrap().stop_deadline, None);
}

/// Also one queued behind the turn that a stopped task woke, while another task has not ended yet.
#[test]
fn a_prompt_queued_after_a_stop_of_background_work_runs() {
    let (mut r, s) = with_work(&["subagent", "shell"]);
    r.request(Request::Stop { session: s.clone() });
    r.fact(&s, Fact::Running);
    working(&mut r, &s, &["shell"]);
    let queued = r.request(send(&s, "go on", false));
    assert!(matches!(
        r.replies(queued).as_slice(),
        [Response::Sent {
            action: SendAction::Queued,
            ..
        }]
    ));
    stopped_turn(&mut r, &s);
    let from = r.effects.len();
    r.fact(&s, Fact::Running);
    r.advance(20_000);
    assert_eq!((stopped(&r, from), r.closes(&s)), ((vec![], 0), 0));
}

#[test]
fn a_prompt_sent_after_a_stop_of_background_work_runs() {
    let (mut r, s) = with_work(&["a"]);
    r.request(Request::Stop { session: s.clone() });
    let from = r.effects.len();
    r.request(send(&s, "go on", false));
    r.fact(&s, Fact::Running);
    working(&mut r, &s, &[]);
    r.advance(20_000);
    assert_eq!((stopped(&r, from), r.closes(&s)), ((vec![], 0), 0));
    assert_eq!(r.state(&s), State::Running);
}

/// The question goes with the subagent that asked it, while the other task runs on.
#[test]
fn a_stop_on_a_background_questions_card_ends_the_work_behind_it() {
    let (mut r, s) = with_work(&["subagent", "shell"]);
    let mut card = question("q");
    card.detached = true;
    r.fact(&s, Fact::Card(card));
    let from = r.effects.len();
    r.request(Request::Stop { session: s.clone() });
    assert_eq!(stopped(&r, from).0, ["subagent", "shell"]);
    let idle = r.wait(&[&s], |w| w.idle = true);
    card_gone(&mut r, &s);
    assert_eq!(r.state(&s), State::BackgroundWork);
    working(&mut r, &s, &["shell"]);
    let again = r.wait(&[&s], |w| w.idle = true);
    assert_eq!(r.report(again), None, "not idle yet");
    working(&mut r, &s, &[]);
    assert_eq!(r.wakes(again), Some((code::DONE, vec![Wake::Done])));
    assert!(r.report(idle).is_some());
}

/// Its Stop is for the turn on the screen, which may have ended as it was pressed.
#[test]
fn the_apps_stop_leaves_background_work_alone() {
    let (mut r, s) = with_work(&["a"]);
    let from = r.effects.len();
    r.input(Input::Ui {
        chat: Box::new(UiChat {
            conn: 9,
            session: SessionId::new(&s).unwrap(),
            window: String::new(),
            command: ChatCommand::Stop,
        }),
        picks: None,
    });
    assert_eq!(stopped(&r, from).0, Vec::<&str>::new());
    r.advance(20_000);
    let row = r.m.session(&s).unwrap();
    assert_eq!((row.state, row.background), (State::BackgroundWork, 1));
    assert_eq!(r.closes(&s), 0);
}

#[test]
fn a_stop_the_cli_ignores_ends_the_host_after_its_grace() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    let conn = r.request(Request::Stop { session: s.clone() });
    assert!(matches!(
        r.replies(conn).as_slice(),
        [Response::Stopped {
            escalate_after_ms: 10_000,
            ..
        }]
    ));
    r.advance(9_999);
    assert_eq!(r.closes(&s), 0);
    r.advance(1);
    assert_eq!(r.closes(&s), 1);
    r.fact(&s, exit(true));
    let w = r.wait(&[&s], |_| {});
    assert_eq!(
        (r.state(&s), r.wakes(w)),
        (State::Cold, Some((code::DONE, vec![Wake::Done]))),
        "interrupted, never failed"
    );

    let t = r.spawned(Provider::Claude, None);
    r.request(Request::Stop { session: t.clone() });
    r.fact(
        &t,
        Fact::TurnEnded {
            ok: false,
            interrupted: true,
            text: None,
        },
    );
    r.advance(20_000);
    assert_eq!(
        (r.closes(&t), r.state(&t)),
        (0, State::Idle),
        "a CLI that honoured the stop keeps its host"
    );
}

#[test]
fn a_spawn_with_no_handshake_is_refused_at_its_deadline() {
    let mut r = Rig::new();
    let conn = r.request(Request::Spawn {
        automation: None,
        provider: Provider::Agy,
        cwd: "/w".into(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: None,
    });
    let id = r.started().unwrap();
    r.advance(90_000);
    assert!(
        matches!(r.replies(conn).as_slice(), [Response::Error { message, .. }] if message.contains("did not finish starting"))
    );
    assert_eq!(r.closes(&id), 1);
}

#[test]
fn attached_or_pending_prevents_exit_but_never_suppresses_the_idle_reap() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    r.ended(&s, "ok");
    r.input(super::Input::Presence {
        attached: true,
        pending: false,
    });
    r.advance(30 * MIN);
    assert_eq!(r.closes(&s), 1);
    r.fact(&s, exit(true));
    r.advance(2 * MIN);
    r.input(super::Input::Presence {
        attached: false,
        pending: true,
    });
    r.advance(2 * MIN);
    assert_eq!(r.exits(), 0);
    r.input(super::Input::Presence {
        attached: false,
        pending: false,
    });
    r.advance(MIN - 1);
    assert_eq!(r.exits(), 0);
    r.advance(1);
    assert_eq!(r.exits(), 1);
}

#[test]
fn background_work_reported_after_the_turn_ended_holds_the_host_and_wait_idle() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    r.ended(&s, "done");
    r.fact(&s, Fact::Background(1));
    assert_eq!(r.state(&s), State::BackgroundWork);
    assert_eq!(
        r.m.session(&s).unwrap().reap_at(30 * MIN),
        None,
        "never reaped while it runs"
    );
    let idle = r.wait(&[&s], |w| w.idle = true);
    assert_eq!(r.report(idle), None);
    r.fact(&s, Fact::Background(0));
    assert_eq!(
        (r.state(&s), r.wakes(idle)),
        (State::Idle, Some((code::DONE, vec![Wake::Done])))
    );
}

#[test]
fn persist_disables_only_the_empty_daemon_deadline() {
    let mut r = Rig::new();
    r.m = super::Machine::new(
        super::Timers {
            persist: true,
            ..Default::default()
        },
        "service".into(),
        0,
    );
    assert_eq!(r.m.next_deadline(), None);
    let s = r.spawned(Provider::Claude, None);
    r.ended(&s, "done");
    r.advance(30 * MIN);
    assert_eq!(r.closes(&s), 1);
    r.fact(&s, exit(true));
    r.advance(5 * MIN);
    assert_eq!(r.exits(), 0);
    assert_eq!(r.m.next_deadline(), None);
}
