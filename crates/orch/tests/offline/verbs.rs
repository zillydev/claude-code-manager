//! Every live verb through the socket, the daemon's loop and ccm-core's `Hosts`, with scripted CLIs and virtual time.

use ccm_core::agy::{Output, Translator};
use ccm_core::driver::{DriverInput, Placement};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{
    Activity, AsyncQuestion, BackgroundTask, BackgroundTaskKind, BackgroundTaskRelation, ChatEvent,
    PromptStage, RunState,
};
use ccm_domain::backend::request::{
    Question, QuestionOption, RequestBody, RequestCard, RequestSource,
};
use claude_code_manager_orch::journal::Journal;
use claude_code_manager_orch::protocol::{
    AnswerSpec, Request, Response, SendAction, State, WaitSpec, Wake, WatchKind, code,
};

use crate::script::{Scripted, next};
use crate::{OrchConfig, Rig, send, stand_in, wait};

const MIN: u64 = 60_000;

fn waited(response: Response) -> claude_code_manager_orch::protocol::WaitReport {
    match response {
        Response::Waited(report) => report,
        other => panic!("not a wait report: {other:?}"),
    }
}

/// The id the hosts gave the newest prompt they wrote to `host`.
fn last_prompt(host: &Scripted) -> ccm_domain::backend::chat::PromptId {
    host.inputs()
        .into_iter()
        .rev()
        .find_map(|i| {
            if let DriverInput::Prompt { prompt, .. } = i {
                Some(prompt)
            } else {
                None
            }
        })
        .unwrap()
}

pub(super) fn watch_session(rig: &Rig, s: &str) -> claude_code_manager_orch::client::Responses {
    let mut watch = rig.open(Request::Watch {
        sessions: vec![s.to_owned()],
        tools_only: false,
    });
    assert_eq!(
        watch.next().unwrap().unwrap(),
        Response::Watching {
            sessions: vec![s.to_owned()]
        }
    );
    watch
}

#[test]
fn a_starting_daemon_closes_open_folders_and_keeps_its_journal_private() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &std::path::Path| path.metadata().unwrap().permissions().mode() & 0o777;
    let dir = tempfile::tempdir().unwrap();
    let cfg = OrchConfig::in_dir(dir.path());
    let journal = cfg.state_dir.join("journal");
    let folders = [&cfg.config_dir, &cfg.state_dir, &journal];
    for dir in folders {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let rig = Rig::start_in(dir);
    let (session, _host) = rig.spawn(Provider::Claude, None);
    assert_eq!(folders.map(|d| mode(d)), [0o700; 3]);
    assert_eq!(mode(&journal.join(format!("{session}.jsonl"))), 0o600);
}

#[test]
fn spawn_wait_send_ls_watch_stop_and_close_run_end_to_end() {
    let rig = Rig::start();
    let (s, host) = rig.spawn(Provider::Claude, None);
    assert_eq!(host.prompts(), [("go".to_string(), false)]);
    assert_eq!(
        host.spec.session.as_str(),
        s,
        "Claude starts under the id the daemon minted"
    );

    let mut watch = watch_session(&rig, &s);
    let mut pending = rig.open(wait(&[&s]));
    host.say(ChatEvent::BlockStart {
        message_id: "m".into(),
        index: 0,
        block: ccm_domain::backend::chat::BlockKind::ToolUse,
        tool_name: Some("Bash".into()),
        tool_id: Some("t".into()),
    });
    host.turn_ended("built it");
    let report = waited(pending.next().unwrap().unwrap());
    assert_eq!(
        (
            report.code,
            report.sessions[0].wake,
            report.sessions[0].state
        ),
        (code::DONE, Wake::Done, State::Idle)
    );
    assert_eq!(
        report.sessions[0].read,
        format!("ccm session read {s} --tail")
    );
    let lines: Vec<_> = (0..3)
        .map(|_| match watch.next().unwrap().unwrap() {
            Response::Watch(l) => (l.kind, l.text),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        lines,
        [
            (WatchKind::Tool, "Bash".into()),
            (WatchKind::Reply, "built it".into()),
            (WatchKind::State, "idle".into())
        ]
    );

    assert_eq!(
        rig.one(send(&s, "test it", false)),
        Response::Sent {
            session: s.clone(),
            action: SendAction::Started
        }
    );
    assert_eq!(host.prompts().last(), Some(&("test it".to_string(), false)));
    host.say(ChatEvent::Run {
        run: RunState::Running,
    });
    let Response::Listing(listing) = rig.one(Request::Ls(Default::default())) else {
        panic!("not a listing")
    };
    assert_eq!(
        (
            listing.sessions.len(),
            listing.sessions[0].state,
            listing.offline
        ),
        (1, State::Running, false)
    );
    assert!(listing.free_disk_bytes.is_some_and(|b| b > 0));

    assert!(matches!(
        rig.one(Request::Stop { session: s.clone() }),
        Response::Stopped { .. }
    ));
    assert!(
        host.inputs()
            .iter()
            .any(|i| matches!(i, DriverInput::Interrupt { .. })),
        "stop interrupts the turn"
    );
    host.say(ChatEvent::TurnEnded {
        ok: false,
        interrupted: true,
        local: false,
        text: None,
    });
    assert_eq!(
        waited(rig.one(wait(&[&s]))).code,
        code::DONE,
        "a stopped turn is done, never failed"
    );

    assert_eq!(
        rig.one(Request::Close {
            sessions: vec![s.clone()],
            all: false
        }),
        Response::Closed {
            sessions: vec![s.clone()]
        }
    );
    assert!(host.closed());
    let Response::Listing(listing) = rig.one(Request::Ls(Default::default())) else {
        panic!("not a listing")
    };
    assert_eq!(
        listing.sessions[0].state,
        State::Cold,
        "close keeps the session, cold"
    );
}

#[test]
fn wait_and_the_journal_preserve_the_agy_failure_message() {
    let rig = Rig::start();
    let (s, host) = rig.spawn(Provider::Agy, Some("agy-1"));
    let message = "API error (attempt 1): stream idle timeout";
    host.say(ChatEvent::Failure {
        failure: serde_json::from_value(serde_json::json!({
            "kind": "server_error", "message": message, "prompts": [last_prompt(&host)]
        }))
        .unwrap(),
    });
    host.say(ChatEvent::TurnEnded {
        ok: false,
        interrupted: false,
        local: false,
        text: None,
    });

    let report = waited(rig.one(wait(&[&s])));
    assert_eq!(report.code, code::FAILED);
    assert_eq!(
        report.sessions[0].failure.as_deref(),
        Some(message),
        "Agy must emit Failure before TurnEnded so wait records the cause"
    );
    let saved = Journal::new(&rig.cfg.state_dir).load();
    assert_eq!(saved[0].failure.as_deref(), Some(message));
}

#[test]
fn send_now_interrupts_claude_steers_codex_and_opencode_and_is_agys_plain_steer() {
    for (provider, plain) in [
        (Provider::Claude, SendAction::Queued),
        (Provider::Codex, SendAction::Queued),
        (Provider::Agy, SendAction::Steered),
        (Provider::OpenCode, SendAction::Queued),
    ] {
        let rig = Rig::start();
        let (s, host) = rig.spawn(
            provider,
            (provider != Provider::Claude).then_some("native-1"),
        );
        host.say(ChatEvent::Prompt {
            prompt: last_prompt(&host),
            stage: PromptStage::Started,
        });
        let now = if provider == Provider::Agy {
            SendAction::Steered
        } else if provider == Provider::Claude {
            SendAction::Interrupted
        } else {
            SendAction::Steered
        };
        assert_eq!(
            rig.one(send(&s, "plain", false)),
            Response::Sent {
                session: s.clone(),
                action: plain
            },
            "{provider:?}"
        );
        assert_eq!(
            rig.one(send(&s, "urgent", true)),
            Response::Sent {
                session: s.clone(),
                action: now
            },
            "{provider:?}"
        );
        let written: Vec<(String, Placement)> = host.places()[1..].to_vec();
        let stopped = host.inputs().into_iter().find_map(|i| match i {
            DriverInput::Interrupt { hold_queue, .. } => Some(hold_queue),
            _ => None,
        });
        let (want, stop) = match provider {
            // Both wait in the client: plain for the turn's end, urgent for the stop it asked for.
            Provider::Claude => (Vec::new(), Some(true)),
            Provider::Codex => (
                vec![
                    ("plain".to_string(), Placement::Queue),
                    ("urgent".to_string(), Placement::Steer),
                ],
                None,
            ),
            Provider::Agy => (
                vec![
                    ("plain".to_string(), Placement::Steer),
                    ("urgent".to_string(), Placement::Steer),
                ],
                None,
            ),
            // Its own queue starts by itself after a failed turn, so plain waits in the client.
            Provider::OpenCode => (vec![("urgent".to_string(), Placement::Steer)], None),
        };
        assert_eq!(written, want, "{provider:?}: what reached the CLI mid-turn");
        assert_eq!(
            stopped, stop,
            "{provider:?}: only Claude's --now stops the turn"
        );
    }
}

#[test]
fn a_codex_async_note_wakes_wait_once_with_2_and_send_now_steers_the_turn() {
    let rig = Rig::start();
    let (s, host) = rig.spawn(Provider::Codex, Some("019b-codex"));
    assert_eq!(s, "019b-codex", "spawn prints Codex's own id");
    let mut pending = rig.open(wait(&[&s]));
    host.say(ChatEvent::AsyncNote {
        text: "Which db?".into(),
        questions: vec![AsyncQuestion {
            title: "db".into(),
            options: vec!["pg".into()],
        }],
    });
    let report = waited(pending.next().unwrap().unwrap());
    assert_eq!(
        (
            report.code,
            report.sessions[0].wake,
            report.sessions[0].state
        ),
        (code::INPUT, Wake::Note, State::Running)
    );
    assert_eq!(report.sessions[0].notes[0].questions[0].options, ["pg"]);
    let mut again = rig.open(wait(&[&s]));
    host.say(ChatEvent::Prompt {
        prompt: last_prompt(&host),
        stage: PromptStage::Started,
    });
    assert_eq!(
        rig.one(send(&s, "use pg", true)),
        Response::Sent {
            session: s.clone(),
            action: SendAction::Steered
        }
    );
    assert_eq!(
        host.places().last(),
        Some(&("use pg".to_string(), Placement::Steer)),
        "Codex steers the running turn with it"
    );
    host.turn_ended("migrated to pg");
    let report = waited(again.next().unwrap().unwrap());
    assert_eq!(
        (report.code, report.sessions[0].notes.len()),
        (code::DONE, 1),
        "the note woke once and repeats in the final report"
    );
}

#[test]
fn background_work_wakes_wait_when_the_turn_ends_and_wait_idle_when_it_finishes() {
    let rig = Rig::start();
    let (s, host) = rig.spawn(Provider::Claude, None);
    host.say(ChatEvent::Activity {
        activity: Activity {
            background: 1,
            ..Activity::default()
        },
    });
    let mut idle = rig.open(Request::Wait(WaitSpec {
        sessions: vec![s.clone()],
        idle: true,
        ..WaitSpec::default()
    }));
    host.turn_ended("tests running in the background");
    let report = waited(rig.one(wait(&[&s])));
    assert_eq!(
        (
            report.code,
            report.sessions[0].state,
            report.sessions[0].background
        ),
        (code::DONE, State::BackgroundWork, 1)
    );
    rig.advance(60 * MIN);
    rig.sync();
    assert!(
        !host.closed(),
        "background work keeps the host past the idle TTL"
    );
    host.say(ChatEvent::Activity {
        activity: Activity::default(),
    });
    let report = waited(idle.next().unwrap().unwrap());
    assert_eq!(
        (report.code, report.sessions[0].state),
        (code::DONE, State::Idle)
    );
}

/// Codex and Agy end none of it one by one: their hosts hear a plain Stop.
#[test]
fn a_stop_between_turns_ends_each_background_task_and_ls_counts_them_until_they_ended() {
    let rig = Rig::start();
    for (provider, native) in [
        (Provider::Claude, None),
        (Provider::OpenCode, Some("ses_background")),
    ] {
        let (s, host) = rig.spawn(provider, native);
        let task = |id: &str| BackgroundTask {
            id: id.into(),
            kind: BackgroundTaskKind::Shell,
            title: "build".into(),
            detail: None,
            started_at_ms: None,
            relation: BackgroundTaskRelation::Running,
            can_stop: true,
            tool_use_id: None,
        };
        let work = |ids: &[&str]| ChatEvent::BackgroundTasks {
            tasks: ids.iter().map(|id| task(id)).collect(),
        };
        host.say(work(&["one", "two"]));
        host.turn_ended("both run in the background");
        rig.sync();
        let stopped = rig.one(Request::Stop { session: s.clone() });
        assert!(
            matches!(
                stopped,
                Response::Stopped {
                    interrupted: true,
                    ..
                }
            ),
            "{stopped:?}"
        );
        let mut idle = rig.open(Request::Wait(WaitSpec {
            sessions: vec![s.clone()],
            idle: true,
            ..WaitSpec::default()
        }));
        rig.sync();
        let sent = host.inputs().split_off(1);
        let stop = |task: &str| DriverInput::StopTask { task: task.into() };
        assert_eq!(sent, [stop("one"), stop("two")], "{provider:?}");
        let report = waited(rig.one(wait(&[&s])));
        assert_eq!(
            (report.sessions[0].state, report.sessions[0].background),
            (State::BackgroundWork, 2)
        );
        host.say(work(&[]));
        let report = waited(idle.next().unwrap().unwrap());
        assert_eq!(
            (report.code, report.sessions[0].state),
            (code::DONE, State::Idle)
        );
    }
}

#[test]
fn an_answer_reaches_the_cli_and_a_stale_request_id_is_refused() {
    let rig = Rig::start();
    let (s, host) = rig.spawn(Provider::Claude, None);
    let option = |v: &str| QuestionOption {
        value: v.into(),
        label: v.into(),
        description: None,
        preview: None,
    };
    let question = Question {
        key: "db".into(),
        header: None,
        text: "Which db?".into(),
        options: vec![option("sqlite"), option("pg")],
        multi_select: false,
        other: None,
        secret: false,
    };
    let card = RequestCard::new(
        "req-7",
        RequestSource::ClaudeQuestion,
        RequestBody::Questions {
            questions: vec![question],
        },
        None,
    );
    host.say(ChatEvent::Run {
        run: RunState::RequiresAction,
    });
    host.say(ChatEvent::Request { card });
    let report = waited(rig.one(wait(&[&s])));
    let request = report.sessions[0]
        .card
        .as_ref()
        .map(|c| c.request.clone())
        .unwrap();
    assert!(
        report.code == code::INPUT && request.ends_with("-req-7"),
        "the CLI's id, qualified by its host's start: {request}"
    );
    let stale = rig.one(Request::Answer {
        session: s.clone(),
        request: "req-6".into(),
        answer: AnswerSpec::Choose {
            picks: vec!["1".into()],
        },
    });
    assert!(
        matches!(&stale, Response::Error { message, code: 1 } if message.contains("stale")),
        "{stale:?}"
    );
    assert!(
        !host
            .inputs()
            .iter()
            .any(|i| matches!(i, DriverInput::Answer { .. })),
        "a stale answer never reaches the CLI"
    );
    let ok = rig.one(Request::Answer {
        session: s.clone(),
        request: request.clone(),
        answer: AnswerSpec::Choose {
            picks: vec!["2".into()],
        },
    });
    assert_eq!(
        ok,
        Response::Answered {
            session: s.clone(),
            request
        }
    );
    assert!(
        host.inputs()
            .iter()
            .any(|i| matches!(i, DriverInput::Answer { card, .. } if card.id == "req-7"))
    );
}

fn deliver(host: &Scripted, out: Output) {
    for event in out.events {
        host.say(event);
    }
}

fn agy_detached_request_after_turn(rig: &Rig) -> (String, Scripted, Translator, String) {
    use serde_json::{Value, json};

    let (s, host) = rig.spawn(Provider::Agy, Some("agy-1"));
    host.turn_ended("background task started");
    let mut agy = Translator::new(host.spec.clone());
    agy.start();
    agy.on_line(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#, 0);
    agy.on_line(
        r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agy-1"}}"#,
        0,
    );
    let ask = json!({
        "jsonrpc": "2.0", "id": "q", "method": "session/request_permission",
        "params": {
            "toolCall": {"toolCallId": "interaction_1", "title": "Which db?"},
            "options": [{"optionId": "sqlite", "name": "SQLite", "kind": "allow_once"}]
        }
    });
    deliver(&host, agy.on_line(&ask.to_string(), 0));
    let report = waited(rig.one(wait(&[&s])));
    let request = report.sessions[0].card.as_ref().unwrap().request.clone();
    assert!(matches!(
        rig.one(send(&s, "next", false)),
        Response::Sent {
            action: SendAction::Started,
            ..
        }
    ));
    let prompt = host.inputs().pop().unwrap();
    let start = agy.input(prompt, 0).unwrap();
    let rpc = serde_json::from_str::<Value>(&start.lines[0]).unwrap();
    assert_eq!(rpc["method"], "session/prompt");
    deliver(&host, start);
    let end = json!({"jsonrpc":"2.0", "id":rpc["id"], "result":{"stopReason":"end_turn"}});
    deliver(&host, agy.on_line(&end.to_string(), 0));

    (s, host, agy, request)
}

#[test]
fn an_agy_answer_reaches_the_detached_request_after_another_turn_ends() {
    use serde_json::Value;

    let rig = Rig::start();
    let (s, host, mut agy, request) = agy_detached_request_after_turn(&rig);
    let answer = rig.one(Request::Answer {
        session: s.clone(),
        request: request.clone(),
        answer: AnswerSpec::Choose {
            picks: vec!["1".into()],
        },
    });
    assert_eq!(
        answer,
        Response::Answered {
            session: s.clone(),
            request
        }
    );
    let reply = agy.input(host.inputs().pop().unwrap(), 0).unwrap();
    let wire = serde_json::from_str::<Value>(&reply.lines[0]).unwrap();
    assert_eq!(wire["id"], "q");
    assert_eq!(wire["result"]["outcome"]["optionId"], "sqlite");
    deliver(&host, reply);
    assert_eq!(waited(rig.one(wait(&[&s]))).sessions[0].wake, Wake::Done);
}

#[test]
fn stop_cancels_the_detached_request_after_another_turn_without_closing_agy() {
    let rig = Rig::start();
    let (s, host, mut agy, _) = agy_detached_request_after_turn(&rig);
    let Response::Stopped {
        interrupted: true,
        escalate_after_ms,
        ..
    } = rig.one(Request::Stop { session: s.clone() })
    else {
        panic!("stop should interrupt detached work");
    };
    let interrupt = host.inputs().pop().unwrap();
    assert!(
        matches!(interrupt, DriverInput::Interrupt { .. }),
        "restore detached work so the queue forwards stop"
    );
    deliver(&host, agy.input(interrupt, 0).unwrap());
    assert_eq!(probe(&rig, &s), Wake::Done);
    rig.advance(escalate_after_ms + 1);
    rig.sync();
    assert!(
        !host.closed(),
        "cancelling the card must disarm stop escalation"
    );
    assert_eq!(
        rig.one(send(&s, "again", false)),
        Response::Sent {
            session: s,
            action: SendAction::Started
        }
    );
}

#[test]
fn quiet_ttl_and_the_daemons_own_exit_run_on_virtual_time() {
    let mut rig = Rig::start();
    let (s, host) = rig.spawn(Provider::Agy, Some("agy-1"));
    let mut pending = rig.open(wait(&[&s]));
    rig.advance(5 * MIN);
    let report = waited(pending.next().unwrap().unwrap());
    assert_eq!(
        (report.code, report.sessions[0].wake),
        (code::QUIET, Wake::Quiet)
    );
    host.turn_ended("done");
    rig.advance(30 * MIN);
    host.await_closed();
    rig.sync();
    let Response::Listing(listing) = rig.one(Request::Ls(Default::default())) else {
        panic!()
    };
    assert_eq!(
        listing.sessions[0].state,
        State::Cold,
        "reaped after the idle TTL: {listing:?}"
    );
    rig.advance(MIN);
    rig.exited();
    assert!(
        !rig.socket().exists(),
        "an exiting daemon removes its socket"
    );
}

/// Claude, which starts a session under its id whether or not its file is there yet; an Agy or Codex session resumes
/// only from its file (ccm-core's `Launch::spec`), which a scripted CLI never writes.
#[test]
fn a_reaped_session_resumes_under_its_id_on_the_next_send() {
    let rig = Rig::start();
    let (s, host) = rig.spawn(Provider::Claude, None);
    host.turn_ended("first");
    rig.advance(30 * MIN);
    host.await_closed();
    rig.sync();
    assert_eq!(
        rig.one(send(&s, "second", false)),
        Response::Sent {
            session: s.clone(),
            action: SendAction::Resumed
        }
    );
    let resumed = next(&rig.started);
    assert_eq!(
        (resumed.spec.session.as_str(), resumed.prompts()),
        (s.as_str(), vec![("second".to_string(), false)])
    );
}

#[test]
fn a_crash_fails_the_wait_with_3() {
    let rig = Rig::start();
    let (s, host) = rig.spawn(Provider::Claude, None);
    let mut pending = rig.open(wait(&[&s]));
    host.crash();
    let report = waited(pending.next().unwrap().unwrap());
    assert_eq!(
        (
            report.code,
            report.sessions[0].wake,
            report.sessions[0].state
        ),
        (code::FAILED, Wake::HostDied, State::Failed)
    );
}

#[test]
fn watch_reports_the_last_streamed_text_block_of_a_claude_turn() {
    use ccm_domain::backend::chat::BlockKind;
    let rig = Rig::start();
    let (s, host) = rig.spawn(Provider::Claude, None);
    let mut watch = watch_session(&rig, &s);
    let block = |index, kind| ChatEvent::BlockStart {
        message_id: "m1".into(),
        index,
        block: kind,
        tool_name: None,
        tool_id: None,
    };
    let delta = |index, text: &str| ChatEvent::Delta {
        message_id: "m1".into(),
        index,
        text: text.into(),
    };
    host.say(block(0, BlockKind::Text));
    host.say(delta(0, "Let me look."));
    host.say(block(1, BlockKind::ToolUse));
    host.say(delta(1, "{\"cmd\":\"ls\"}"));
    host.say(block(2, BlockKind::Text));
    host.say(delta(2, "All "));
    host.say(delta(2, "done."));
    host.say(ChatEvent::TurnEnded {
        ok: true,
        interrupted: false,
        local: false,
        text: None,
    });
    let Response::Watch(line) = watch.next().unwrap().unwrap() else {
        panic!("expected a watch line");
    };
    assert_eq!(
        (line.kind, line.text.as_str()),
        (WatchKind::Reply, "All done.")
    );
}

/// A `wait` that answers at once: `Timeout` while a wait would still pend, else what it would wake with.
fn probe(rig: &Rig, s: &str) -> Wake {
    let spec = WaitSpec {
        sessions: vec![s.into()],
        timeout_ms: Some(0),
        ..WaitSpec::default()
    };
    waited(rig.one(Request::Wait(spec))).sessions[0].wake
}

#[test]
fn a_wait_after_a_queued_or_interrupting_send_wakes_when_the_new_turn_ends() {
    for now in [false, true] {
        let rig = Rig::start();
        let (s, host) = rig.spawn(Provider::Claude, None);
        let a = last_prompt(&host);
        let action = if now {
            SendAction::Interrupted
        } else {
            SendAction::Queued
        };
        assert_eq!(
            rig.one(send(&s, "b", now)),
            Response::Sent {
                session: s.clone(),
                action
            }
        );
        assert_eq!(
            last_prompt(&host),
            a,
            "Claude's b waits in the client for a's turn to end"
        );
        let stops = |host: &Scripted| {
            host.inputs()
                .iter()
                .filter(|i| matches!(i, DriverInput::Interrupt { .. }))
                .count()
        };
        assert_eq!(
            stops(&host),
            usize::from(now),
            "now={now}: --now stops a's turn"
        );
        let mut pending = rig.open(wait(&[&s]));
        host.say(ChatEvent::Prompt {
            prompt: a.clone(),
            stage: if now {
                PromptStage::Cancelled
            } else {
                PromptStage::Completed
            },
        });
        host.say(ChatEvent::TurnEnded {
            ok: !now,
            interrupted: now,
            local: false,
            text: Some("reply a".into()),
        });
        rig.sync();
        let b = last_prompt(&host);
        assert_ne!(b, a, "now={now}: b written once a's turn ended");
        assert_eq!(
            probe(&rig, &s),
            Wake::Timeout,
            "now={now}: turn a ended, and b is written but has yet to start"
        );
        host.say(ChatEvent::Prompt {
            prompt: b.clone(),
            stage: PromptStage::Started,
        });
        host.say(ChatEvent::Prompt {
            prompt: b,
            stage: PromptStage::Completed,
        });
        host.say(ChatEvent::TurnEnded {
            ok: true,
            interrupted: false,
            local: false,
            text: Some("reply b".into()),
        });
        let report = waited(pending.next().unwrap().unwrap());
        assert_eq!(
            (report.code, report.sessions[0].wake),
            (code::DONE, Wake::Done),
            "now={now}"
        );
    }
}

#[test]
fn a_session_resumed_from_disk_reads_as_interrupted_after_a_daemon_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = OrchConfig::in_dir(dir.path());
    let id = "5c6d7e8f-0000-4000-8000-00000000beef";
    claude_session_file(&cfg, &dir.path().display().to_string(), id);
    let daemon = stand_in::start(&cfg, &[]);
    assert_eq!(
        stand_in::one(&cfg, &send(id, "more", false)),
        Response::Sent {
            session: id.into(),
            action: SendAction::Resumed
        }
    );
    drop(daemon);
    cfg.runtime_dir = dir.path().join("run2");
    let _restart = stand_in::start(&cfg, &[]);
    let report = waited(stand_in::one(&cfg, &wait(&[id])));
    assert_eq!(
        report.sessions[0].read,
        format!("ccm session read {id} --from 1")
    );
    assert_eq!(
        (report.code, report.sessions[0].wake),
        (code::FAILED, Wake::HostDied),
        "{report:?}"
    );
}

#[test]
fn a_wait_whose_client_hung_up_never_takes_a_later_waits_note() {
    let rig = Rig::start();
    let (s, host) = rig.spawn(Provider::Codex, Some("019b-hangup"));
    let abandoned = rig.open(wait(&[&s]));
    rig.sync();
    drop(abandoned);
    // The hang-up reaches the loop from its connection's own thread; two round trips let it land first.
    rig.sync();
    rig.sync();
    let mut second = rig.open(wait(&[&s]));
    rig.sync();
    host.say(ChatEvent::AsyncNote {
        text: "Which db?".into(),
        questions: Vec::new(),
    });
    let report = waited(second.next().unwrap().unwrap());
    assert_eq!(
        (report.code, report.sessions[0].wake),
        (code::INPUT, Wake::Note)
    );
}

/// Through a daemon restarted on the same journal: its `Hosts` never saw the session, so only the resume says who
/// the worker is.
#[test]
fn a_resumed_worker_hears_its_own_session_and_its_parent_again() {
    let mut rig = Rig::start();
    let mut pending = rig.open(Request::Spawn {
        automation: None,
        provider: Provider::Claude,
        cwd: rig.work(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: Some("parent-1".into()),
    });
    let host = next(&rig.started);
    host.handshake(None);
    let Some(Ok(Response::Spawned { session: s, .. })) = pending.next() else {
        panic!("no spawn")
    };
    host.turn_ended("done");
    assert!(matches!(
        rig.one(Request::Close {
            sessions: vec![s.clone()],
            all: false
        }),
        Response::Closed { .. }
    ));

    rig.advance(rig.cfg.timers.daemon_idle_ms);
    rig.exited();
    let mut restart = rig.cfg.clone();
    restart.runtime_dir = rig.dir.path().join("run2");
    let (factory, started) = crate::script::Factory::new();
    let clock = std::sync::Arc::new(claude_code_manager_orch::clock::VirtualClock::new());
    rig.daemon = Some(
        claude_code_manager_orch::daemon::start(restart.clone(), clock, Some(factory)).unwrap(),
    );
    let sent = claude_code_manager_orch::client::request(&restart, &send(&s, "again", false), None)
        .unwrap()
        .deadline(crate::NEVER)
        .next();
    assert_eq!(
        sent.unwrap().unwrap(),
        Response::Sent {
            session: s.clone(),
            action: SendAction::Resumed
        }
    );
    let resumed = next(&started);
    for var in [
        ("CCM_SESSION_ID".to_owned(), s.clone()),
        ("CCM_PARENT_SESSION_ID".to_owned(), "parent-1".to_owned()),
    ] {
        assert!(
            resumed.spec.env.contains(&var),
            "{var:?} missing from {:?}",
            resumed.spec.env
        );
    }
}

pub(super) fn claude_session_file(cfg: &OrchConfig, cwd: &str, id: &str) {
    let line = |kind: &str, n: u32, message: serde_json::Value| {
        serde_json::json!({ "type": kind, "uuid": format!("00000000-0000-4000-8000-{n:012}"), "sessionId": id,
            "cwd": cwd, "timestamp": "2026-12-13T10:00:00Z", "isSidechain": false, "message": message })
        .to_string()
    };
    let text = serde_json::json!([{ "type": "text", "text": "earlier" }]);
    let body = [
        line(
            "user",
            1,
            serde_json::json!({ "role": "user", "content": "hi" }),
        ),
        line(
            "assistant",
            2,
            serde_json::json!({ "role": "assistant", "model": "m", "content": text }),
        ),
    ];
    let file = cfg.claude_root.join(format!("projects/-w/{id}.jsonl"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, body.join("\n") + "\n").unwrap();
}

#[test]
fn a_prefix_two_sessions_share_is_refused_as_ambiguous() {
    let rig = Rig::start();
    for id in [
        "abcdef12-0000-4000-8000-000000000001",
        "abcdef12-0000-4000-8000-000000000002",
    ] {
        claude_session_file(&rig.cfg, &rig.work(), id);
    }
    for request in [send("abcdef12", "hi", false), wait(&["abcdef12"])] {
        let refused = rig.one(request);
        assert!(
            matches!(&refused, Response::Error { message, code: 1 } if message.contains("'abcdef12' matches 2 sessions")),
            "{refused:?}"
        );
    }
    assert_eq!(
        rig.one(send("abcdef12-0000-4000-8000-000000000001", "hi", false)),
        Response::Sent {
            session: "abcdef12-0000-4000-8000-000000000001".into(),
            action: SendAction::Resumed
        },
        "the whole id still resolves"
    );
}

#[test]
fn ls_filters_dead_hosts_before_limiting_and_only_probes_warm_branches() {
    use claude_code_manager_orch::protocol::LsSpec;

    let mut rig = Rig::start();
    let git = rig.dir.path().join("work/.git");
    std::fs::create_dir(&git).unwrap();
    std::fs::write(git.join("HEAD"), "ref: refs/heads/feature\n").unwrap();
    let (dead, host) = rig.spawn(Provider::Claude, None);
    host.crash();
    assert_eq!(waited(rig.one(wait(&[&dead]))).code, 3);
    let (idle, host) = rig.spawn(Provider::Claude, None);
    host.turn_ended("settled");
    assert_eq!(waited(rig.one(wait(&[&idle]))).code, 0);
    let (active, _host) = rig.spawn(Provider::Claude, None);
    let list = |live, limit| {
        let Response::Listing(l) = rig.one(Request::Ls(LsSpec { live, limit })) else {
            panic!("missing listing")
        };
        l
    };
    let full = list(false, None);
    assert_eq!(full.sessions[0].session, dead);
    assert_eq!(full.sessions[0].branch, None);
    assert_eq!(full.sessions[1].session, active);
    assert_eq!(full.sessions[2].session, idle);
    assert!(
        full.sessions[1..]
            .iter()
            .all(|r| r.branch.as_deref() == Some("feature"))
    );
    let first = list(true, Some(1));
    assert_eq!(first.sessions, full.sessions[1..2]);
    assert_eq!(first.omitted, 1);
    let empty = list(true, Some(0));
    assert!(empty.sessions.is_empty());
    assert_eq!(empty.omitted, 2);
    rig.one(Request::Close {
        sessions: vec![],
        all: true,
    });
    assert!(
        list(false, None)
            .sessions
            .iter()
            .all(|r| r.branch.is_none())
    );
    rig.advance(rig.cfg.timers.daemon_idle_ms);
    rig.exited();
}
