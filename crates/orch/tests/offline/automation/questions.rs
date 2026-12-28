use super::*;
use ccm_domain::{
    Provider,
    backend::{
        chat::ChatEvent,
        request::{Question, QuestionOption, RequestBody, RequestCard, RequestSource},
    },
};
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
    let mut reply = client::request(
        &site.cfg,
        &Request::Spawn {
            automation: Some(ctx.clone()),
            provider: Provider::Claude,
            cwd: site.cwd.display().to_string(),
            prompt: "hi".into(),
            model: None,
            effort: None,
            parent: Some("owner".into()),
        },
        None,
    )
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
