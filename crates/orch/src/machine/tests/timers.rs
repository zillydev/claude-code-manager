//! Every deadline on virtual time: quiet warnings, background work against `--idle` and the reaper, the idle TTL, a
//! stop's escalation, a handshake that never comes, the daemon's idle exit and a retiring daemon.

use ccm_domain::session::Provider;

use super::super::Fact;
use super::{MIN, Rig, exit, send};
use crate::protocol::{Request, Response, State, Wake, code};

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
    r.advance(10 * MIN);
    assert_eq!(
        r.closes(&s),
        1,
        "idle once the work ended, then reaped after the TTL"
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
fn an_idle_host_is_reaped_after_ten_minutes_and_resumes_cold_on_the_next_send() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Codex, None);
    r.advance(3 * MIN);
    r.ended(&s, "ok");
    assert_eq!(r.m.next_deadline(), Some(13 * MIN));
    r.advance(10 * MIN - 1);
    assert_eq!(r.closes(&s), 0);
    r.advance(1);
    assert_eq!(r.closes(&s), 1);
    r.fact(&s, exit(true));
    assert_eq!(r.state(&s), State::Cold);
    let sent = r.request(send(&s, "later", false));
    assert!(matches!(
        r.replies(sent).as_slice(),
        [Response::Sent {
            action: crate::protocol::SendAction::Resumed,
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
    r.advance(10 * MIN);
    r.fact(&s, exit(true));
    r.advance(MIN - 1);
    assert_eq!(r.exits(), 0);
    r.advance(1);
    assert_eq!(r.exits(), 1);
    assert!(r.m.exited() && r.m.next_deadline().is_none());
    r.advance(MIN);
    assert_eq!(r.exits(), 1, "it exits once");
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
fn a_client_of_another_build_retires_an_idle_daemon_at_once_and_a_busy_one_after_its_turns() {
    let mut r = Rig::new();
    let conn = r.request_as("build-b", Request::Hello);
    assert_eq!(
        r.replies(conn),
        [Response::Hello {
            build: "build-a".into(),
            retiring: true,
            busy: false
        }]
    );
    assert_eq!(r.m.next_deadline(), Some(0));
    r.advance(0);
    assert_eq!(r.exits(), 1, "idle: replaced at once");

    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    r.request_as("build-b", Request::Hello);
    r.advance(MIN);
    assert_eq!(
        (r.exits(), r.closes(&s)),
        (0, 0),
        "busy: its turn finishes first"
    );
    r.ended(&s, "ok");
    r.advance(0);
    assert_eq!(r.closes(&s), 1, "then its idle host is ended");
    r.fact(&s, exit(true));
    r.advance(0);
    assert_eq!(r.exits(), 1);
    let same = r.request(Request::Hello);
    assert!(matches!(
        r.replies(same).as_slice(),
        [Response::Hello { retiring: true, .. }]
    ));
}

#[test]
fn background_work_reported_after_the_turn_ended_holds_the_host_and_wait_idle() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    r.ended(&s, "done");
    r.fact(&s, Fact::Background(1));
    assert_eq!(r.state(&s), State::BackgroundWork);
    assert_eq!(
        r.m.session(&s).unwrap().reap_at(10 * MIN),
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
