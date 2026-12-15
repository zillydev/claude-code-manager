//! A Claude host whose backgrounded command outlives its turn, over the translator replaying `background.jsonl`: the
//! session reads running, and the window and quit guards hold, until the background set empties or the host ends.

use ccm_core::claude::Translator;
use ccm_domain::backend::chat::{ChatCommand, PromptId, SendMode};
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
    for (i, (pipe, line)) in rec.lines.iter().enumerate() {
        match pipe {
            Pipe::Stdin => t.sent(line),
            Pipe::Stdout => {
                t.feed(line, i64::try_from(i).unwrap_or_default()).events.into_iter().for_each(|e| host.say(e));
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
            at("idle", SessionState::Running, true),
            at("tasks:0", SessionState::Idle, false),
            at("running", SessionState::Running, true),
            at("idle", SessionState::Idle, false),
        ],
        "the idle with a task still running reads running and guards the window and the quit"
    );

    let more = r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b2"}]}"#;
    t.feed(more, 1_000).events.into_iter().for_each(|e| host.say(e));
    assert_eq!(state(&h, &s), Some(SessionState::Running), "a task backgrounded between turns");
    host.crash();
    h.until("no host left", |e| matches!(e, Event::Activity(a) if a.is_empty()));
    assert_eq!(h.hosts.guard(None), CloseDecision::Allow, "the tasks died with the CLI");
    assert_eq!(snapshot(&mut h, &s).activity.background, 0, "a dead host counts no background work");
}
