//! What a host keeps for a window that comes later: settings chosen with no host, the provider's info for a session
//! never hosted (across a restart too), the last exit and what it handed back until the next turn, the withdrawable
//! prompts, a failure's texts, the activity row's turn clock and end, and every prompt written ahead to `pending.json`
//! until its CLI takes it.

use std::sync::Arc;

use ccm_core::hosts::{HostStores, Hosts, Launch};
use ccm_core::persist::InfoStore;
use ccm_domain::backend::chat::{
    Applied, ChatCommand, ChatEvent, ChatInfo, HostExit, PromptId, PromptStage, RunState, TurnFailure, TurnOutcome,
};
use ccm_domain::session::Provider;
use ccm_domain::{Command, Event};

use super::script::{Factory, next};
use super::{Harness, claude_info, path, snapshot};
use crate::MAIN;

fn taken(prompt: &PromptId) -> ChatEvent {
    ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Started }
}

#[test]
fn settings_chosen_with_no_host_are_what_a_snapshot_shows() {
    let (factory, _started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("claude-sonnet-4-5".into()) });
    h.chat(&s, MAIN, ChatCommand::SetEffort { effort: Some("low".into()) });
    h.chat(&s, MAIN, ChatCommand::SetUltracode { on: true });
    let settings = Applied {
        model: Some("claude-sonnet-4-5".to_owned()),
        effort: Some("low".to_owned()),
        mode: None,
        ultracode: Some(true),
        fast: None,
    };
    assert_eq!(snapshot(&mut h, &s).settings, settings);
}

#[test]
fn a_session_never_hosted_answers_its_providers_last_info_even_after_a_restart() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let (hosted, never) = (h.session(Provider::Claude), h.session(Provider::Claude));
    let agy = h.session(Provider::Agy);
    assert_eq!(snapshot(&mut h, &never).info, None, "nothing heard yet");
    h.send(&hosted, MAIN, "hi");
    next(&started).say(ChatEvent::Info { info: ChatInfo { session: Some(hosted.clone()), ..claude_info() } });
    assert_eq!(snapshot(&mut h, &never).info, Some(claude_info()), "without the session the CLI named");
    assert_eq!(snapshot(&mut h, &agy).info, None, "another provider's");

    let cached = InfoStore::new(h.dir.path().join("chat-info.json"));
    let stores = HostStores { infos: Arc::new(cached), ..HostStores::returning(Arc::new(h.returned.clone())) };
    let (factory, _) = Factory::new();
    let launch = Launch { claude_root: h.dir.path().join("claude"), ..Launch::default() };
    let (tx, rx) = std::sync::mpsc::channel();
    let restarted =
        Hosts::new(factory, launch, Arc::new(move |batch: Vec<Event>| batch.into_iter().for_each(|e| drop(tx.send(e)))), stores);
    restarted.load_infos();
    restarted.learn(&[super::row(&never, Provider::Claude, &h.work())]);
    restarted.handle(Command::Chat { session: never.clone(), window: MAIN.into(), command: ChatCommand::Snapshot });
    let Ok(Event::Chat(envelope)) = rx.try_recv() else { panic!("a snapshot") };
    let ChatEvent::Snapshot { snapshot } = envelope.event else { panic!("not a snapshot: {envelope:?}") };
    assert_eq!(snapshot.info, Some(claude_info()), "read back from chat-info.json");
}

#[test]
fn a_window_that_starts_listening_hears_each_providers_cached_models() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "hi");
    next(&started).say(ChatEvent::Info { info: claude_info() });
    h.until("the first report", |e| matches!(e, Event::ProviderInfo { .. }));

    let cached = InfoStore::new(h.dir.path().join("chat-info.json"));
    let stores = HostStores { infos: Arc::new(cached), ..HostStores::returning(Arc::new(h.returned.clone())) };
    let (factory, _) = Factory::new();
    let (tx, rx) = std::sync::mpsc::channel();
    let restarted =
        Hosts::new(factory, Launch::default(), Arc::new(move |batch: Vec<Event>| batch.into_iter().for_each(|e| drop(tx.send(e)))), stores);
    restarted.load_infos();
    restarted.handle(Command::WindowOpened { key: MAIN.into(), window_number: Some(7) });
    restarted.handle(Command::WindowListening { key: MAIN.into() });
    let heard: Vec<ChatInfo> = rx.try_iter().filter_map(|e| if let Event::ProviderInfo { info } = e { Some(info) } else { None }).collect();
    assert_eq!(heard, [claude_info()], "read back from chat-info.json, before any session is shown");
}

#[test]
fn a_crash_and_what_it_handed_back_stay_in_the_snapshot_until_the_next_turn() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let one = h.send(&s, MAIN, "one");
    let host = next(&started);
    host.say(taken(&one));
    host.say(ChatEvent::Run { run: RunState::Running });
    h.send(&s, MAIN, "two");
    let exit = HostExit {
        code: Some(134),
        stderr_tail: vec!["abort".into()],
        closed: false,
        at_start: false,
        during_turn: true,
        spawn_failed: false,
    };
    host.say(ChatEvent::Exit { exit: exit.clone() });
    let after = snapshot(&mut h, &s);
    assert_eq!((after.exit, after.returned), (Some(exit), 1), "a reopened window draws the crash notice");

    h.send(&s, MAIN, "again");
    let host = next(&started);
    assert_eq!(snapshot(&mut h, &s).exit.map(|e| e.code), Some(Some(134)), "kept while the new host starts");
    host.say(ChatEvent::Run { run: RunState::Running });
    let running = snapshot(&mut h, &s);
    assert_eq!((running.exit, running.returned), (None, 0), "the next turn clears it");
}

#[test]
fn the_snapshot_names_the_withdrawable_prompts_and_a_failure_carries_its_texts() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let one = h.send(&s, MAIN, "one");
    let host = next(&started);
    host.say(taken(&one));
    host.say(ChatEvent::Run { run: RunState::Running });
    let two = h.send(&s, MAIN, "two");
    let held = snapshot(&mut h, &s);
    assert_eq!(held.withdrawable, std::slice::from_ref(&two), "the client holds it until the turn ends");
    assert_eq!(held.prompts.iter().find(|p| p.prompt == two).map(|p| p.stage), Some(PromptStage::Queued));
    let steer = h.steer(&s, MAIN, "three");
    let steering = snapshot(&mut h, &s);
    assert_eq!(steering.withdrawable, [two], "a steer is never given back on request");
    assert_eq!(steering.prompts.iter().find(|p| p.prompt == steer).map(|p| p.stage), Some(PromptStage::Steering));

    let failure = TurnFailure {
        kind: "server_error".into(),
        status: Some(529),
        message: "Overloaded".into(),
        resets_at: None,
        action_url: None,
        prompts: vec![one],
        texts: Vec::new(),
        stop_reason: None,
        limit: None,
    };
    host.say(ChatEvent::Failure { failure });
    let heard = h.chat_until(&s, "the failure", |e| matches!(e, ChatEvent::Failure { .. }));
    let ChatEvent::Failure { failure } = heard.event else { panic!() };
    assert_eq!(failure.texts, ["one"], "Edit puts the failed prompt back");
    assert_eq!(snapshot(&mut h, &s).failure.map(|f| f.texts), Some(vec!["one".to_owned()]));
}

#[test]
fn the_activity_row_carries_the_turns_clock_and_how_it_ended() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let one = h.send(&s, MAIN, "one");
    let host = next(&started);
    host.say(taken(&one));
    let row = h.chat_until(&s, "the turn's clock", |e| matches!(e, ChatEvent::Activity { .. }));
    let ChatEvent::Activity { activity } = row.event else { panic!() };
    let since = activity.turn_since_ms.unwrap_or_else(|| panic!("a turn clock: {activity:?}"));
    host.say(ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
    let end = h.chat_until(&s, "the end line", |e| matches!(e, ChatEvent::Activity { activity } if activity.ended.is_some()));
    let ChatEvent::Activity { activity } = end.event else { panic!() };
    let ended = activity.ended.unwrap_or_else(|| panic!("an end"));
    assert_eq!((ended.outcome, activity.turn_since_ms, activity.label), (TurnOutcome::Done, None, None));
    assert!(ended.took_ms >= 0 && since > 0, "{ended:?}");
    assert_eq!(snapshot(&mut h, &s).activity.ended, Some(ended), "a snapshot replays the end line");
}

#[test]
fn detached_work_leaves_the_background_count_once_it_ends() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let one = h.send(&s, MAIN, "one");
    let host = next(&started);
    host.say(taken(&one));
    host.say(ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
    host.say(ChatEvent::Detached { active: true });
    assert_eq!(snapshot(&mut h, &s).activity.background, 1, "the detached work counts");
    host.say(ChatEvent::Detached { active: false });
    let row = snapshot(&mut h, &s).activity;
    assert_eq!((row.background, row.ended.map(|e| e.outcome)), (0, Some(TurnOutcome::Done)), "{row:?}");
}

#[test]
fn prompts_are_written_ahead_until_their_cli_takes_them_or_hands_them_back() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let pending = |h: &Harness| -> Vec<String> {
        let all = h.pending.read().unwrap_or_else(|e| panic!("{e}"));
        all.get(&s).map(|p| p.iter().map(|(_, t)| t.clone()).collect()).unwrap_or_default()
    };
    let one = h.send(&s, MAIN, "one");
    assert_eq!(pending(&h), ["one"], "written ahead on send");
    let host = next(&started);
    host.say(taken(&one));
    assert!(pending(&h).is_empty(), "taken");
    h.send(&s, MAIN, "two");
    h.send(&s, MAIN, "three");
    assert_eq!(pending(&h), ["two", "three"]);
    host.crash();
    assert_eq!(h.returned_texts(&s), ["two", "three"]);
    assert!(pending(&h).is_empty() && !h.pending.path().exists(), "handed back, so no longer pending");
}

#[test]
fn a_new_sessions_prompts_are_written_ahead_under_its_folder_until_its_cli_takes_one() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let work = path(&h.work());
    let s = h.minted(Provider::Claude);
    let one = h.send(&s, MAIN, "one");
    let folder = |h: &Harness| std::fs::read_to_string(h.pending.path()).unwrap_or_default().contains(&format!("\"folder\": \"{work}\""));
    assert!(folder(&h), "no file holds the session yet, so a crash hands the text to the folder's start screen");
    next(&started).say(taken(&one));
    h.send(&s, MAIN, "two");
    assert!(!folder(&h), "its CLI took a prompt and writes its file");
}
