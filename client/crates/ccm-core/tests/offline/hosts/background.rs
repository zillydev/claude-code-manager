//! A Claude host whose backgrounded command outlives its turn, over the translator replaying `background.jsonl`: the
//! session reads running, and the window and quit guards hold, until the background set empties or the host ends; the
//! snapshot names the task beside the turn's end line, a Stop on it reaches the driver, and an exit clears it.

use ccm_core::claude::Translator;
use ccm_core::driver::DriverInput;
use ccm_domain::backend::chat::{ChatCommand, PromptId, STOP_TASK, SendMode};
use ccm_domain::session::{Provider, SessionId, SessionState};
use ccm_domain::window::BlockReason;
use ccm_domain::{CloseDecision, Event};

use super::script::{Factory, next};
use super::{Harness, row, snapshot};
use crate::MAIN;
use crate::claude::{Pipe, parsed, recording};

/// What a `system` line says of the run: `idle`, `running` or `tasks:N`.
fn system_note(line: &str) -> Option<String> {
    let v = parsed(line);
    match v["subtype"].as_str()? {
        "session_state_changed" => v["state"].as_str().map(str::to_owned),
        "background_tasks_changed" => Some(format!("tasks:{}", v["tasks"].as_array().map_or(0, Vec::len))),
        _ => None,
    }
}

fn state(h: &Harness, s: &SessionId) -> Option<SessionState> {
    h.hosts.activity().iter().find(|a| a.session == *s).map(|a| a.state)
}

fn running(s: &SessionId) -> CloseDecision {
    CloseDecision::Block(BlockReason { running: vec![s.clone()], awaiting_input: Vec::new() })
}

#[test]
fn a_background_task_keeps_the_session_running_and_guarded_until_the_set_empties() {
    let rec = recording("background");
    let s = rec.session();
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    h.hosts.learn(&[row(&s, Provider::Claude, &h.work())]);
    let Some(user) = rec.stdin().find(|v| v["type"] == "user") else { panic!("background: no prompt") };
    let (prompt, text) = (PromptId(user["uuid"].as_str().unwrap_or_default().into()), user["message"]["content"].as_str());
    h.chat(&s, MAIN, ChatCommand::Send { prompt, text: text.unwrap_or_default().into(), images: Vec::new(), mode: SendMode::Queue });
    let host = next(&started);

    let mut t = Translator::new(&s, None);
    let mut seen = Vec::new();
    let mut between = None;
    for (i, (pipe, line)) in rec.lines.iter().enumerate() {
        match pipe {
            Pipe::Stdin => t.sent(line),
            Pipe::Stdout => {
                t.feed(line, i64::try_from(i).unwrap_or_default()).events.into_iter().for_each(|e| host.say(e));
                if between.is_none() && system_note(line).as_deref() == Some("idle") {
                    between = Some(snapshot(&mut h, &s).activity);
                }
                if let Some(note) = system_note(line) {
                    seen.push((note, state(&h, &s), h.hosts.guard(Some(MAIN)) == running(&s), h.hosts.guard(None) == running(&s)));
                }
            }
            Pipe::Stderr => {}
        }
    }
    let at = |note: &str, state: SessionState, guarded: bool| (note.to_owned(), Some(state), guarded, guarded);
    assert_eq!(
        seen,
        [
            at("running", SessionState::Running, true),
            at("tasks:1", SessionState::Running, true),
            at("idle", SessionState::Background, true),
            at("tasks:0", SessionState::Idle, false),
            at("running", SessionState::Running, true),
            at("idle", SessionState::Idle, false),
        ],
        "the idle with a task still running reads background and guards the window and the quit"
    );

    let Some(between) = between else { panic!("no idle with the task running") };
    let titles: Vec<&str> = between.background_tasks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["Run delayed echo in background"], "a window attaching between turns replays the task");
    assert_eq!((between.label, between.background), (None, 1), "no step phrase hides the turn's end line");
    assert!(between.ended.is_some(), "the end line draws beside the chip");

    let more = r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b2","task_type":"local_bash"}]}"#;
    t.feed(more, 1_000).events.into_iter().for_each(|e| host.say(e));
    assert_eq!(state(&h, &s), Some(SessionState::Background), "a task backgrounded between turns");
    h.send(&s, MAIN, "next");
    assert_eq!(host.prompts().last(), Some(&("next".into(), false)), "a task between turns leaves Claude ready for a new prompt");
    h.chat(&s, MAIN, ChatCommand::StopTask { task: "b2".into() });
    assert!(host.inputs().contains(&DriverInput::StopTask { task: "b2".into() }), "the Stop reaches the live driver");
    host.crash();
    h.until("no host left", |e| matches!(e, Event::Activity(a) if a.is_empty()));
    assert_eq!(h.hosts.guard(None), CloseDecision::Allow, "the tasks died with the CLI");
    let after = snapshot(&mut h, &s).activity;
    assert_eq!((after.background, after.background_tasks.len()), (0, 0), "a dead host counts and names no background work");
    h.chat(&s, MAIN, ChatCommand::StopTask { task: "b2".into() });
    h.until("the stop refused with no host", |e| matches!(e, Event::Chat(c) if matches!(&c.event, ccm_domain::backend::chat::ChatEvent::Refused { what, .. } if what == STOP_TASK)));
}

#[test]
fn a_queued_prompt_drains_when_claudes_turn_ends_while_a_background_task_still_runs() {
    let rec = recording("background");
    let s = rec.session();
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    h.hosts.learn(&[row(&s, Provider::Claude, &h.work())]);
    let Some(user) = rec.stdin().find(|v| v["type"] == "user") else { panic!("background: no prompt") };
    let (prompt, text) = (PromptId(user["uuid"].as_str().unwrap_or_default().into()), user["message"]["content"].as_str());
    h.chat(&s, MAIN, ChatCommand::Send { prompt, text: text.unwrap_or_default().into(), images: Vec::new(), mode: SendMode::Queue });
    let host = next(&started);
    let mut t = Translator::new(&s, None);
    for (i, (pipe, line)) in rec.lines.iter().enumerate() {
        match pipe {
            Pipe::Stdin => t.sent(line),
            Pipe::Stdout => {
                t.feed(line, i64::try_from(i).unwrap_or_default()).events.into_iter().for_each(|e| host.say(e));
                match system_note(line).as_deref() {
                    Some("tasks:1") => {
                        h.send(&s, MAIN, "queued-mid-turn");
                        assert_eq!(host.prompts().len(), 1, "queued prompt waits while Claude's foreground turn runs");
                    }
                    Some("idle") => {
                        assert_eq!(snapshot(&mut h, &s).activity.background, 1, "background task still runs");
                        assert_eq!(
                            host.prompts().last(),
                            Some(&("queued-mid-turn".into(), false)),
                            "queued prompt drains as soon as the foreground turn ends"
                        );
                        break;
                    }
                    _ => {}
                }
            }
            Pipe::Stderr => {}
        }
    }
    host.crash();
}
