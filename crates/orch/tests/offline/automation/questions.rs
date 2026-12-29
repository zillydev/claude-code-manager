use super::*;
use ccm_domain::{
    Provider,
    backend::{
        chat::ChatEvent,
        request::{Question, QuestionOption, RequestBody, RequestCard, RequestSource},
    },
};
use claude_code_manager_core::store::opencode::testkit::Store;
use claude_code_manager_orch::protocol::AnswerSpec;

fn ask(host: &script::Scripted, key: &str) {
    let question = Question {
        key: key.into(),
        header: None,
        text: "Continue?".into(),
        options: vec![QuestionOption {
            value: "yes".into(),
            label: "Yes".into(),
            description: None,
            preview: None,
        }],
        multi_select: false,
        other: None,
        secret: false,
    };
    host.say(ChatEvent::Request {
        card: RequestCard::new(
            key,
            RequestSource::ClaudeQuestion,
            RequestBody::Questions {
                questions: vec![question],
            },
            None,
        ),
    });
}

fn answer(site: &Site, id: &str) {
    let Response::Waited(w) = site.one(crate::wait(&[id])) else {
        panic!()
    };
    let request = w.sessions[0].card.as_ref().unwrap().request.clone();
    let reply = site.one(Request::Answer {
        session: id.into(),
        request,
        answer: AnswerSpec::Choose {
            picks: vec!["1".into()],
        },
    });
    assert!(matches!(reply, Response::Answered { .. }), "{reply:?}");
}

fn linked(
    site: &Site,
    ctx: &Attempt,
    started: &std::sync::mpsc::Receiver<script::Scripted>,
    native: Option<&str>,
) -> (String, script::Scripted) {
    spawned(site, ctx, started, native, Some(ctx.clone()), "owner")
}

/// A spawn under `parent` of the CLI that names its sessions as `native` is, by a command that named the attempt `said`.
fn spawn(site: &Site, native: Option<&str>, said: Option<Attempt>, parent: &str) -> Request {
    let opencode = native.is_some_and(|id| id.starts_with("ses_"));
    Request::Spawn {
        automation: said,
        provider: if opencode {
            Provider::OpenCode
        } else {
            Provider::Claude
        },
        cwd: site.cwd.display().to_string(),
        prompt: "hi".into(),
        model: None,
        effort: None,
        parent: Some(parent.into()),
    }
}

/// A session spawned under `parent` that must count as one of the attempt `ctx`, which its command named as `said`.
fn spawned(
    site: &Site,
    ctx: &Attempt,
    started: &std::sync::mpsc::Receiver<script::Scripted>,
    native: Option<&str>,
    said: Option<Attempt>,
    parent: &str,
) -> (String, script::Scripted) {
    let mut reply = client::request(&site.cfg, &spawn(site, native, said, parent), None)
        .unwrap()
        .deadline(NEVER);
    let host = script::next(started);
    let state = site.state().active.unwrap();
    assert!(
        state
            .sessions
            .iter()
            .any(|s| s.session == host.spec.session.as_str())
    );
    assert!(ctx.env().iter().all(|p| host.spec.env.contains(p)));
    assert!(
        !host
            .spec
            .env
            .iter()
            .any(|(k, _)| k == "CCM_AUTOMATION_SLOT")
    );
    host.handshake(native);
    let Some(Ok(Response::Spawned { session, .. })) = reply.next() else {
        panic!()
    };
    (session, host)
}

#[test]
fn two_questions_rejection_rekey_and_cancel_wait_for_the_entire_attempt() {
    let mut site = Site::new("exec /bin/sleep 90", "[policy]\ntimeout='5s'");
    let (factory, started) = script::Factory::new();
    site.start(Some(factory));
    let run = site.run();
    let files = site.running(run, 1);
    let ctx = site.attempt(run, 1);
    let (a, first) = linked(&site, &ctx, &started, Some("native-one"));
    let (b, second) = linked(&site, &ctx, &started, None);
    assert_eq!(
        site.state().active.unwrap().sessions[0]
            .canonical_id
            .as_deref(),
        Some("native-one")
    );
    ask(&first, "a");
    ask(&second, "b");
    let parked = |value| {
        site.until(|r| {
            r.active.as_ref().is_some_and(|a| {
                a.phase
                    == if value {
                        Phase::Waiting
                    } else {
                        Phase::Running
                    }
            })
        })
    };
    parked(true);
    assert!(matches!(
        files.command(&ctx, RunRequest::Advance(9000)).unwrap(),
        RunResponse::Hello {
            parked: true,
            awake_remaining_ms: 5000,
            ..
        }
    ));
    answer(&site, &a);
    first.say(ChatEvent::RequestSettled {
        request: "a".into(),
        ok: true,
        error: None,
    });
    assert!(matches!(
        files.attach(&ctx).unwrap().1,
        RunResponse::Hello { parked: true, .. }
    ));
    answer(&site, &b);
    second.say(ChatEvent::RequestSettled {
        request: "b".into(),
        ok: false,
        error: Some("try again".into()),
    });
    let Response::Waited(report) = site.one(crate::wait(&[&b])) else {
        panic!()
    };
    assert_eq!(report.code, 2);
    parked(true);
    answer(&site, &b);
    second.say(ChatEvent::RequestSettled {
        request: "b".into(),
        ok: true,
        error: None,
    });
    parked(false);
    let release = second.hold_exit();
    site.cli(&["cancel", &run.to_string()]);
    assert!(poll_until(NEVER, || second.closed()));
    assert!(site.state().active.is_some());
    release.send(()).unwrap();
    site.until(|r| r.active.is_none());
    assert!(first.closed() && second.closed());
}

/// OpenCode runs a subagent's commands without what its session was given, the attempt included, and the session's own
/// too once a terminal opened it.
#[test]
fn what_an_opencode_session_or_its_subagent_spawns_is_its_attempts_too() {
    const TOP: &str = "ses_d43e4c2d8ffe7y0FRdesX63X7G";
    let mut site = Site::new("exec /bin/sleep 90", "");
    let store = Store::at(site.cfg.claude_root.with_file_name("opencode").as_path());
    let mut top = store.begin(TOP, "/w", 1_000);
    top.user("go").spawn("ses_child", "look");
    let (factory, started) = script::Factory::new();
    site.start(Some(factory));
    let run = site.run();
    site.running(run, 1);
    let ctx = site.attempt(run, 1);
    let (session, top) = linked(&site, &ctx, &started, Some(TOP));
    assert_eq!(session, TOP);
    let workers =
        [TOP, "ses_child"].map(|caller| spawned(&site, &ctx, &started, None, None, caller));

    top.turn_ended("done");
    site.one(Request::Close {
        sessions: vec![TOP.into()],
        all: false,
    });
    let counted = site.state().active.unwrap().sessions.len();
    // The user's own terminal goes on with the one, and no other CLI's command loses what names its attempt.
    let others = [TOP, workers[0].0.as_str()].map(|caller| {
        let mut reply = client::request(&site.cfg, &spawn(&site, None, None, caller), None)
            .unwrap()
            .deadline(NEVER);
        let other = script::next(&started);
        other.handshake(None);
        assert!(matches!(reply.next(), Some(Ok(Response::Spawned { .. }))));
        let now = site.state().active.unwrap().sessions.len();
        assert_eq!(now, counted, "{caller}");
        other
    });

    site.cli(&["cancel", &run.to_string()]);
    site.until(|r| r.active.is_none());
    assert!(
        workers.iter().all(|(_, worker)| worker.closed()),
        "they end with the attempt"
    );
    assert!(!others.iter().any(script::Scripted::closed));
}

#[test]
fn a_finished_attempts_host_cannot_park_a_later_run() {
    let mut site = Site::new("while [ ! -f release ]; do /bin/sleep 0.02; done", "");
    let (factory, started) = script::Factory::new();
    site.start(Some(factory));
    let run = site.run();
    site.running(run, 1);
    let (_, old) = linked(&site, &site.attempt(run, 1), &started, None);
    fs::write(site.cwd.join("release"), "").unwrap();
    site.until(|r| r.active.is_none());
    fs::remove_file(site.cwd.join("release")).unwrap();
    let next = site.run();
    let f = site.running(next, 1);
    ask(&old, "late");
    site.one(Request::Hello);
    site.cli(&["doctor"]);
    assert!(matches!(
        f.attach(&site.attempt(next, 1)).unwrap().1,
        RunResponse::Hello { parked: false, .. }
    ));
    site.cli(&["cancel", &next.to_string()]);
    site.until(|r| r.active.is_none());
    assert!(!old.closed());
}

#[test]
fn late_rekey_updates_settled_history_and_notifies_the_attached_desktop() {
    let mut site = Site::new("while [ ! -f release ]; do /bin/sleep 0.02; done", "");
    let (factory, started) = script::Factory::new();
    site.start(Some(factory));
    let mut desktop = super::desktop::Desktop::attach(&site);
    let run = site.run();
    site.running(run, 1);
    let (provisional, host) = linked(&site, &site.attempt(run, 1), &started, None);
    fs::write(site.cwd.join("release"), "").unwrap();
    desktop.doc("settled run with provisional id", |a| {
        a.active.is_none()
            && a.latest
                .as_ref()
                .is_some_and(|r| r.sessions().any(|s| s.as_str() == provisional))
    });

    host.handshake(Some("late-native"));
    site.one(Request::Hello);
    let rows = site.db.history(site.id).entries().unwrap();
    let settled = rows
        .iter()
        .find(|e| e.run_id == run && e.transition == "settled")
        .unwrap();
    assert_eq!(settled.sessions[0].session, provisional);
    assert_eq!(
        settled.sessions[0].canonical_id.as_deref(),
        Some("late-native")
    );
    desktop.doc("unsolicited update with the provider id", |a| {
        a.latest
            .as_ref()
            .is_some_and(|r| r.sessions().any(|s| s.as_str() == "late-native"))
    });
}
