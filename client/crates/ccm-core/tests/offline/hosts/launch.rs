//! How a host starts (each provider's command line, environment and resume decision, the settings chosen before and
//! while it runs), who may send, and the snapshot a window attaching mid-turn gets.

use ccm_core::driver::DriverInput;
use ccm_domain::backend::chat::{BlockKind, ChatCommand, ChatEvent, PromptStage, RunState};
use ccm_domain::backend::settings::AgyConfig;
use ccm_domain::session::Provider;
use ccm_domain::{Command, Event};

use super::script::{Factory, next};
use super::{Harness, OTHER};
use crate::MAIN;

#[test]
fn each_provider_starts_with_its_own_environment_and_resumes_only_a_file_it_has() {
    let (factory, started) = Factory::new();
    let mut h = Harness::with(factory, |launch, dir| {
        launch.claude_config_dir = Some(dir.join("claude"));
        launch.agy_config = AgyConfig { execution_mode: "plan".into(), auto_approve: true, sandbox: true, ..AgyConfig::default() };
    });
    h.window(MAIN);
    let (fresh, kept, agy) = (h.session(Provider::Claude), h.session(Provider::Claude), h.session(Provider::Agy));
    let project = h.dir.path().join("claude/projects/-work");
    std::fs::create_dir_all(&project).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(project.join(format!("{kept}.jsonl")), "").unwrap_or_else(|e| panic!("{e}"));

    h.send(&fresh, MAIN, "a");
    h.send(&kept, MAIN, "b");
    h.send(&agy, MAIN, "c");
    let [fresh, kept, agy] = [next(&started), next(&started), next(&started)];
    assert!(!fresh.spec.resume && kept.spec.resume, "Claude resumes iff projects/*/<id>.jsonl exists");
    let config = ("CLAUDE_CONFIG_DIR".to_string(), h.dir.path().join("claude").display().to_string());
    assert!(fresh.spec.env.contains(&config), "{:?}", fresh.spec.env);
    assert!(!agy.spec.resume, "no conversations/<id>.db yet");
    let home = ("HOME".to_string(), h.dir.path().join("agy").display().to_string());
    assert!(agy.spec.env.contains(&home) && !agy.spec.env.iter().any(|(k, _)| k == "CLAUDE_CONFIG_DIR"), "{:?}", agy.spec.env);
    assert_eq!(agy.spec.program_args, ["--dangerously-skip-permissions", "--sandbox"]);
    assert_eq!(agy.spec.mode.as_deref(), Some("plan"), "Settings' execution mode");
    assert!(fresh.spec.program_args.is_empty() && fresh.spec.mode.is_none());
}

#[test]
fn settings_chosen_before_or_while_a_host_runs_hold_for_every_later_start() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("opus".into()) });
    h.chat(&s, MAIN, ChatCommand::SetMode { mode: "plan".into() });
    let said = ChatEvent::Settings { model: Some("opus".into()), effort: None, mode: Some("plan".into()) };
    assert_eq!(h.chats(&s).last(), Some(&said), "the windows hear what the next start asks for");
    h.send(&s, MAIN, "go");
    let first = next(&started);
    assert_eq!((first.spec.model.as_deref(), first.spec.mode.as_deref()), (Some("opus"), Some("plan")));

    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("sonnet".into()) });
    h.chat(&s, MAIN, ChatCommand::SetEffort { effort: Some("high".into()) });
    let inputs = first.inputs();
    assert!(inputs.contains(&DriverInput::SetModel { model: Some("sonnet".into()) }), "the running CLI switches: {inputs:?}");
    first.crash();
    h.send(&s, MAIN, "again");
    let second = next(&started);
    let spec = (second.spec.model.as_deref(), second.spec.effort.as_deref(), second.spec.mode.as_deref());
    assert_eq!(spec, (Some("sonnet"), Some("high"), Some("plan")), "the last choice, not the first");
}

#[test]
fn an_agy_model_picked_after_an_effort_is_what_the_next_start_asks_for() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    h.send(&s, MAIN, "go");
    let first = next(&started);
    h.chat(&s, MAIN, ChatCommand::SetEffort { effort: Some("low".into()) });
    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("gemini-4-carbon-high".into()) });
    first.crash();
    h.send(&s, MAIN, "again");
    let second = next(&started);
    let spec = (second.spec.model.as_deref(), second.spec.effort.as_deref());
    assert_eq!(spec, (Some("gemini-4-carbon-high"), None), "agy's model id carries its effort: the pick replaces it");

    h.chat(&s, MAIN, ChatCommand::SetEffort { effort: Some("low".into()) });
    second.crash();
    h.send(&s, MAIN, "once more");
    let third = next(&started);
    let spec = (third.spec.model.as_deref(), third.spec.effort.as_deref());
    assert_eq!(spec, (Some("gemini-4-carbon-high"), Some("low")), "an effort after the model applies over it");
}

#[test]
fn only_an_open_window_sends_and_nothing_sends_once_the_app_quits() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.send(&s, OTHER, "from a window never opened");
    assert!(h.refusals(&s).iter().any(|(what, why)| what == "send" && why.contains(OTHER)), "{:?}", h.refusals(&s));
    h.hosts.shutdown();
    h.send(&s, MAIN, "too late");
    assert!(h.refusals(&s).iter().any(|(_, why)| why.contains("quitting")), "{:?}", h.refusals(&s));
    assert!(started.try_recv().is_err(), "no host started");
}

#[test]
fn a_window_attaching_mid_turn_gets_the_turn_so_far_at_the_seq_it_covers() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let prompt = h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    host.say(ChatEvent::StreamStart { message_id: "m1".into(), model: Some("opus".into()), prompts: vec![prompt.clone()] });
    host.say(ChatEvent::BlockStart { message_id: "m1".into(), index: 0, block: BlockKind::Text, tool_name: None, tool_id: None });
    for text in ["hel", "lo"] {
        host.say(ChatEvent::Delta { message_id: "m1".into(), index: 0, text: text.into() });
    }
    host.say(ChatEvent::BlockStop { message_id: "m1".into(), index: 0 });
    host.say(ChatEvent::Settled { message_id: "m1".into(), index: 0, uuid: "u1".into() });
    host.say(ChatEvent::CommandOutput { uuid: None, text: "printed".into() });
    h.cmd(Command::WindowOpened { key: OTHER.into(), window_number: None });
    h.chat(&s, OTHER, ChatCommand::Snapshot);

    let snap = h.chat_until(&s, "the snapshot", |e| matches!(e, ChatEvent::Snapshot { .. }));
    let before = h.seen.iter().filter_map(|e| if let Event::Chat(env) = e { Some(env.seq) } else { None }).rev().nth(1);
    assert_eq!(Some(snap.seq), before, "it takes no seq of its own");
    let ChatEvent::Snapshot { snapshot } = snap.event else { panic!() };
    assert_eq!((snapshot.run, snapshot.prompts), (RunState::Running, vec![(prompt, "go".to_string(), PromptStage::Started)]));
    let stream = vec![
        ChatEvent::StreamStart { message_id: "m1".into(), model: Some("opus".into()), prompts: Vec::new() },
        ChatEvent::BlockStart { message_id: "m1".into(), index: 0, block: BlockKind::Text, tool_name: None, tool_id: None },
        ChatEvent::Delta { message_id: "m1".into(), index: 0, text: "hello".into() },
        ChatEvent::BlockStop { message_id: "m1".into(), index: 0 },
        ChatEvent::Settled { message_id: "m1".into(), index: 0, uuid: "u1".into() },
        ChatEvent::CommandOutput { uuid: None, text: "printed".into() },
    ];
    assert_eq!(snapshot.stream, stream);

    host.say(ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
    h.chat(&s, OTHER, ChatCommand::Snapshot);
    let snap = h.chat_until(&s, "the snapshot after the turn", |e| matches!(e, ChatEvent::Snapshot { .. }));
    let ChatEvent::Snapshot { snapshot } = snap.event else { panic!() };
    assert!(snapshot.stream.is_empty(), "the file holds a settled turn: {:?}", snapshot.stream);
}
