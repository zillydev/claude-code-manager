//! OpenCode through `RealBackend`: what it offers before a session exists, another window's turns, a fork and Delete, on a
//! service that plays what ccm's own driver once asked the real one, and that nothing a window merely shows starts it.

use ccm_core::opencode::WORKING;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, PromptId, PromptStage, SendMode};
use ccm_domain::backend::request::{RequestAnswer, RequestBody};
use ccm_domain::backend::transcript::Transcript;
use ccm_domain::usage::UsageUpdate;
use ccm_domain::{Command, Event, Provider, SessionId, SessionState};

use super::Rig;
use crate::opencode::place::Place;
use crate::opencode::stage::{Stage, configure, said};
use crate::{MAIN, NEVER, ended};

fn rig(stage: &Stage, auto_approve: bool) -> Rig {
    let rig = Rig::with(|_, config| configure(&stage.place, config, auto_approve));
    rig.window(MAIN);
    rig
}

fn listed(rig: &mut Rig, s: &SessionId) {
    rig.send(Command::LoadSessions);
    rig.sessions_until("its row", |rows| rows.iter().any(|r| r.id == *s && r.provider == Provider::OpenCode));
}

/// A session as a window shows it.
struct View {
    id: u64,
    shown: Transcript,
    /// How much of what the backend sent it has seen.
    seen: usize,
}

impl View {
    fn open(rig: &mut Rig, id: u64, s: &SessionId) -> View {
        rig.send(Command::OpenTranscript { view: id, session: s.clone(), branch: None });
        let answers = |e: &Event| matches!(e, Event::Transcript { view, .. } | Event::TranscriptFailed { view, .. } if *view == id);
        match rig.until("the transcript", answers) {
            Event::Transcript { transcript, .. } => View { id, shown: transcript, seen: 0 },
            other => panic!("{other:?}"),
        }
    }

    /// Follows the session until `text` is the last thing in it.
    fn until(&mut self, rig: &mut Rig, text: &str) -> Vec<String> {
        loop {
            for event in &rig.drain()[self.seen..] {
                match event {
                    Event::TranscriptDelta { view, delta } if *view == self.id => drop(self.shown.apply(delta.clone())),
                    _ => {}
                }
            }
            self.seen = rig.seen.len();
            let said = said(&self.shown);
            if said.last().is_some_and(|last| last == text) {
                return said;
            }
            assert!(rig.wakes.recv_timeout(NEVER).is_ok(), "{text} never came after {said:?}");
        }
    }
}

fn hears(rig: &mut Rig, s: &SessionId, said: &str) {
    rig.chat_until(s, said, |e| matches!(e, ChatEvent::Delta { text, .. } if text.contains(said)));
}

/// The end of the turn that ends next: whether it was stopped, and its last words.
fn turn(rig: &mut Rig, s: &SessionId) -> (bool, String) {
    let ChatEvent::TurnEnded { ok, interrupted, text, .. } = rig.chat_until(s, "the turn's end", ended).event else { panic!() };
    assert!(ok, "{:?}", rig.chats(s));
    (interrupted, text.unwrap_or_default().trim_end().to_owned())
}

fn steer(rig: &Rig, s: &SessionId, text: &str) -> PromptId {
    let prompt = PromptId(uuid::Uuid::new_v4().to_string());
    rig.chat(s, ChatCommand::Send { prompt: prompt.clone(), text: text.into(), images: Vec::new(), mode: SendMode::Steer });
    prompt
}

/// Deletes `s`, whose row then leaves the list; or why not.
fn delete(rig: &mut Rig, s: &SessionId) -> Result<(), String> {
    let mark = rig.mark();
    rig.send(Command::Delete { sessions: vec![s.clone()] });
    let Event::Deleted { sessions, refused, warnings } = rig.until("the delete", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert_eq!(warnings, Vec::<String>::new());
    if let [(of, why)] = refused.as_slice() {
        assert!(of == s && sessions.is_empty());
        return Err(why.clone());
    }
    assert_eq!((sessions.as_slice(), refused.len()), (std::slice::from_ref(s), 0));
    // The poller may have seen it go before the answer came.
    rig.rewind(mark);
    rig.sessions_until("the list without it", |rows| rows.iter().all(|r| r.id != *s));
    Ok(())
}

fn is_opencode(e: &Event) -> bool {
    matches!(e, Event::ProviderInfo { info } if info.provider == Provider::OpenCode)
}

#[test]
fn choosing_opencode_starts_its_service_and_what_that_lists_can_be_picked_for_the_first_send() {
    let stage = Stage::down("models");
    let mut rig = rig(&stage, true);
    rig.send(Command::ChooseProvider { provider: Provider::OpenCode });
    let Event::ProviderInfo { info } = rig.until("the models", is_opencode) else { panic!() };
    let models: Vec<(&str, Option<&str>)> = info.models.iter().map(|m| (m.id.as_str(), m.vendor.as_deref())).collect();
    assert_eq!(models, [("stub/m", Some("Stub")), ("stub/plain", Some("Stub")), ("stub/wide", Some("Stub"))]);
    assert_eq!(stage.starts(), 1);
    // They are known now: choosing it again, and a new session shown, ask nothing.
    rig.send(Command::ChooseProvider { provider: Provider::OpenCode });
    let s = rig.new_session(Provider::OpenCode);
    rig.chat(&s, ChatCommand::Snapshot);
    rig.chat(&s, ChatCommand::SetModel { model: Some("stub/wide".into()) });
    rig.chat(&s, ChatCommand::SetEffort { effort: Some("max".into()) });
    rig.chat(&s, ChatCommand::SetMode { mode: "plan".into() });
    rig.prompt(&s, "Say planned");
    let Event::SessionRekeyed { to: s, .. } = rig.until("its own id", |e| matches!(e, Event::SessionRekeyed { .. })) else { panic!() };
    let stream = rig.chat_until(&s, "the reply", |e| matches!(e, ChatEvent::StreamStart { .. })).event;
    let ChatEvent::StreamStart { model, effort, .. } = stream else { panic!() };
    assert_eq!((model.as_deref(), effort.as_deref()), (Some("stub/wide"), Some("max")));
    assert_eq!(turn(&mut rig, &s), (false, "Planned.".into()));
    listed(&mut rig, &s);
    let mut view = View::open(&mut rig, 1, &s);
    assert_eq!(said(&view.shown), ["> Say planned", "Planned."]);
    rig.prompt(&s, "Say more");
    assert_eq!(turn(&mut rig, &s), (false, "More.".into()));
    view.until(&mut rig, "More.");
    rig.backend.shutdown();
    stage.done();
}

#[test]
fn a_terminals_turn_is_shown_answered_and_joined_and_is_left_alone_when_the_chat_closes() {
    let stage = Stage::new("terminal");
    let mut rig = rig(&stage, true);
    let s = stage.stored();
    listed(&mut rig, &s);
    let mut view = View::open(&mut rig, 1, &s);
    let [theirs, again] = ["Say theirs", "Count theirs"].map(|text| stage.terminal(text));
    rig.prompt(&s, "Say ours");
    assert_eq!(turn(&mut rig, &s), (false, "Ours.".into()));

    drop(theirs);
    let ChatEvent::Request { card } = rig.chat_until(&s, "their card", |e| matches!(e, ChatEvent::Request { .. })).event else { panic!() };
    let RequestBody::Permission(asked) = &card.body else { panic!("{card:?}") };
    assert_eq!(asked.reason.as_deref(), Some("Another OpenCode window has a prompt in this turn."), "so ccm does not answer it by itself");
    rig.host_state(&s, SessionState::AwaitingInput);
    rig.chat(&s, ChatCommand::Answer { request: card.id, answer: RequestAnswer::Permit { option: "once".into(), reason: None } });
    let joined = steer(&rig, &s, "And say mine");
    assert_eq!(turn(&mut rig, &s), (false, "Mine.".into()));
    rig.chat_until(&s, "the steer", |e| *e == ChatEvent::Prompt { prompt: joined.clone(), stage: PromptStage::Completed });
    let all = ["> Say hello", "Hello.", "> Say ours", "Ours.", "> Say theirs", "shell: Some(\"theirs\\n\")", "> And say mine", "Mine."];
    assert_eq!(view.until(&mut rig, "Mine."), all);

    drop(again);
    hears(&mut rig, &s, "part3");
    rig.host_state(&s, SessionState::Running);
    assert_eq!(delete(&mut rig, &s), Err(WORKING.to_owned()), "as its host knows");
    rig.chat(&s, ChatCommand::Close { force: true });
    rig.chat_until(&s, "the exit", |e| matches!(e, ChatEvent::Exit { exit } if exit.closed));
    assert_eq!(delete(&mut rig, &s), Err(WORKING.to_owned()), "as the service says: it runs on");

    // A Stop is the user's, whoever's the turn is; the prompt that opened the chat for it comes back.
    let mine = rig.prompt(&s, "Say where you are");
    rig.chat_until(&s, "it to be on its way", |e| *e == ChatEvent::Prompt { prompt: mine.clone(), stage: PromptStage::Steering });
    rig.host_state(&s, SessionState::Running);
    rig.chat(&s, ChatCommand::Stop);
    assert!(turn(&mut rig, &s).0);
    let back = rig.chat_until(&s, "the prompt", |e| matches!(e, ChatEvent::Returned { .. })).event;
    assert!(matches!(&back, ChatEvent::Returned { prompts, .. } if *prompts == [mine]), "{back:?}");
    rig.host_state(&s, SessionState::Idle);
    assert_eq!(delete(&mut rig, &s), Ok(()), "an idle chat of ours is closed for it");
    rig.backend.shutdown();
    stage.done();
}

#[test]
fn a_fork_is_listed_first_goes_on_by_itself_and_is_archived_beside_its_parents_open_chat() {
    let stage = Stage::new("fork");
    let mut rig = rig(&stage, false);
    let s = stage.stored();
    listed(&mut rig, &s);
    rig.prompt(&s, "Say three");
    assert_eq!(turn(&mut rig, &s), (false, "Three.".into()));
    let parent = View::open(&mut rig, 1, &s).shown;
    let points: Vec<String> = parent.turns.iter().filter_map(|t| t.fork_uuid.clone()).collect();
    assert_eq!(points.len(), 3, "each finished turn, the one just heard as well");

    let mark = rig.mark();
    rig.send(Command::Fork { session: s.clone(), at_message: points[1].clone(), ask: 4 });
    let Event::Forked { made, ask, .. } = rig.until("the fork", |e| matches!(e, Event::Forked { .. })) else { panic!() };
    let copy = made.unwrap();
    assert!(ask == 4 && copy.as_str().starts_with("ses_") && copy != s);
    let lists = |e: &Event| matches!(e, Event::Sessions(rows) if rows.iter().any(|r| r.id == copy));
    assert!(rig.seen[mark..].iter().any(lists), "the fork is listed before the window hears of it");
    assert_eq!(said(&View::open(&mut rig, 2, &copy).shown), said(&parent)[..4]);
    rig.prompt(&copy, "Say four");
    assert_eq!(turn(&mut rig, &copy), (false, "Four.".into()));
    assert_eq!(said(&View::open(&mut rig, 3, &s).shown), said(&parent), "its parent is as it was");

    rig.host_state(&copy, SessionState::Idle);
    assert_eq!(delete(&mut rig, &copy), Ok(()));
    rig.host_state(&s, SessionState::Idle);
    rig.backend.shutdown();
    stage.done();
}

/// A start runs again every turn that was left unfinished and every automation that is due.
#[test]
fn a_session_shown_a_new_one_nobody_chose_a_provider_for_and_the_limits_start_no_service() {
    let place = Place::new();
    let id = "ses_d43dd33bcffeL1SgWUQFwQRoOU";
    place.db.begin(id, &place.root.join("work").display().to_string(), 1_798_452_727_000).user("one").reply("1", &[]).idle("succeeded");
    let mut rig = Rig::with(|_, config| configure(&place, config, true));
    rig.window(MAIN);
    let s = crate::sid(id);
    listed(&mut rig, &s);
    assert_eq!(said(&View::open(&mut rig, 1, &s).shown), ["> one", "1"]);
    rig.chat(&s, ChatCommand::Snapshot);
    rig.send(Command::NewSession { cwd: rig.dirs().work.display().to_string(), ask: 1 });
    let Event::SessionCreated { session: new, .. } = rig.until("the new session", |e| matches!(e, Event::SessionCreated { .. })) else {
        panic!()
    };
    rig.chat(&new, ChatCommand::Snapshot);
    rig.send(Command::RefreshUsage { provider: Some(Provider::OpenCode) });
    rig.until("no limits", |e| matches!(e, Event::Usage { provider: Provider::OpenCode, update: UsageUpdate::Missing }));

    // Each was asked for all the same: once a service runs, the next showing has its lists.
    place.lists();
    while !rig.drain().iter().any(is_opencode) {
        rig.chat(&s, ChatCommand::Snapshot);
        rig.chat_until(&s, "the snapshot", |e| matches!(e, ChatEvent::Snapshot { .. }));
    }
    assert_eq!(place.runs(), Vec::<Vec<String>>::new());
}
