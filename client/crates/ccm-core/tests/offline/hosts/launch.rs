//! How a host starts (each provider's command line, environment and resume decision, the settings chosen before and
//! while it runs, a live run's scratch folders), who may send, and the snapshot a window attaching mid-turn gets.

use ccm_core::claude::SKIP_PERMISSIONS_ENV;
use ccm_core::driver::{DriverInput, Permissions};
use ccm_core::opencode::GONE;
use ccm_core::real::scratch::Scratch;
use ccm_domain::backend::chat::{
    Applied, BlockKind, ChatCommand, ChatEvent, ChatInfo, HeldPrompt, HostExit, ImageAttachment, ModelChoice, PromptId, PromptStage,
    RunState, SendMode,
};
use ccm_domain::backend::settings::AgyConfig;
use ccm_domain::session::{Provider, SessionId};
use ccm_domain::{Command, Event};
use claude_code_manager_core::store::opencode::testkit::Store;

use super::script::{Factory, exit, next};
use super::{Harness, OTHER, row};
use crate::MAIN;

#[test]
fn each_provider_starts_with_its_own_environment_and_resumes_only_a_file_it_has() {
    let (factory, started) = Factory::new();
    let mut h = Harness::with(factory, |launch, dir| {
        launch.claude_config_dir = Some(dir.join("claude"));
        launch.agy_config = AgyConfig { execution_mode: "plan".into(), auto_approve: true, sandbox: true, ..AgyConfig::default() };
    });
    h.window(MAIN);
    let (fresh, kept, agy, gone) =
        (h.session(Provider::Claude), h.session(Provider::Claude), h.session(Provider::Agy), h.session(Provider::Agy));
    std::fs::remove_file(h.agy_db(&gone)).unwrap_or_else(|e| panic!("{e}"));
    let project = h.dir.path().join("claude/projects/-work");
    std::fs::create_dir_all(&project).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(project.join(format!("{kept}.jsonl")), "").unwrap_or_else(|e| panic!("{e}"));

    h.send(&fresh, MAIN, "a");
    h.send(&kept, MAIN, "b");
    h.send(&agy, MAIN, "c");
    h.send(&gone, MAIN, "d");
    let [fresh, kept, agy] = [next(&started), next(&started), next(&started)];
    assert!(started.try_recv().is_err(), "a listed Agy session whose database went starts no `session/new`");
    assert_eq!(h.returned_texts(&gone), ["d"]);
    assert!(!fresh.spec.resume && kept.spec.resume, "Claude resumes iff projects/*/<id>.jsonl exists");
    let config = ("CLAUDE_CONFIG_DIR".to_string(), h.dir.path().join("claude").display().to_string());
    assert!(fresh.spec.env.contains(&config), "{:?}", fresh.spec.env);
    assert!(agy.spec.resume, "Agy resumes its conversations/<id>.db");
    let home = ("HOME".to_string(), h.dir.path().join("agy").display().to_string());
    assert!(agy.spec.env.contains(&home) && !agy.spec.env.iter().any(|(k, _)| k == "CLAUDE_CONFIG_DIR"), "{:?}", agy.spec.env);
    assert_eq!(agy.spec.program_args, ["--dangerously-skip-permissions", "--sandbox"]);
    assert_eq!(agy.spec.mode.as_deref(), Some("plan"), "Settings' execution mode");
    assert!(fresh.spec.program_args.is_empty() && fresh.spec.mode.is_none());
}

#[test]
fn an_opencode_session_resumes_only_while_its_database_holds_it() {
    const KEPT: &str = "ses_d43dd33bcffeL1SgWUQFwQRoOU";
    let (factory, started) = Factory::new();
    let store = Store::of(&["multi"]);
    let home = store.home.clone();
    let mut h = Harness::with(factory, |launch, _| {
        launch.opencode_home = Some(home);
        launch.opencode_config.auto_approve = false;
    });
    h.window(MAIN);
    let id = |raw: &str| SessionId::new(raw).unwrap();
    let (kept, gone) = (id(KEPT), id("ses_d43dd33bcffeArchivedSinceXX"));
    h.hosts.learn(&[row(&kept, Provider::OpenCode, &h.work()), row(&gone, Provider::OpenCode, &h.work())]);
    let fresh = h.minted(Provider::OpenCode);
    for (session, text) in [(&kept, "a"), (&gone, "b"), (&fresh, "c")] {
        h.send(session, MAIN, text);
    }
    let (kept, fresh) = (next(&started), next(&started));
    assert!(started.try_recv().is_err(), "a listed session whose row went would carry on as another");
    assert_eq!(h.returned_texts(&gone), ["b"]);
    let exits = h.chats(&gone);
    assert!(exits.iter().any(|e| matches!(e, ChatEvent::Exit { exit } if exit.stderr_tail == [GONE])), "{exits:?}");
    assert_eq!((kept.spec.resume, fresh.spec.resume), (true, false));
    for spec in [&kept.spec, &fresh.spec] {
        assert_eq!((spec.permissions, &spec.title), (Permissions::default(), &None), "it titles itself, and asks as Settings say");
    }
}

/// The session's own record says what it runs on, which a terminal may change between two hosts of ours.
#[test]
fn an_opencode_session_that_opened_starts_next_on_what_it_keeps_itself() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.minted(Provider::OpenCode);
    let picks = |host: &super::script::Scripted| (host.spec.model.clone(), host.spec.effort.clone(), host.spec.mode.clone());
    let some = |text: &str| Some(text.to_owned());
    h.chat(&s, MAIN, ChatCommand::SetModel { model: some("stub/m") });
    h.chat(&s, MAIN, ChatCommand::SetEffort { effort: some("high") });
    h.chat(&s, MAIN, ChatCommand::SetMode { mode: "plan".into() });
    h.send(&s, MAIN, "one");
    let refused = next(&started);
    assert_eq!(picks(&refused), (some("stub/m"), some("high"), some("plan")));
    refused.say(ChatEvent::Exit { exit: HostExit { at_start: true, ..exit(false) } });
    h.send(&s, MAIN, "two");
    let again = next(&started);
    assert_eq!(picks(&again), picks(&refused), "the session was never made, so nothing else keeps them");

    // What the refused start said the folder lists, of which the user picks another.
    let listed = |id: &str, efforts: &[&str]| {
        let efforts = efforts.iter().map(|e| (*e).to_owned()).collect();
        ModelChoice { id: id.into(), efforts, ..ModelChoice::default() }
    };
    let models = vec![listed("stub/wide", &["default", "high", "max"]), listed("stub/plain", &["default", "low"])];
    again.say(ChatEvent::Info { info: ChatInfo { provider: Provider::OpenCode, models, ..ChatInfo::default() } });
    again.say(ChatEvent::Exit { exit: HostExit { at_start: true, ..exit(false) } });
    let wants = |h: &Harness| h.hosts.admission(&s).map(|(_, _, wants)| (wants.model, wants.effort)).unwrap();
    h.chat(&s, MAIN, ChatCommand::SetModel { model: some("stub/wide") });
    assert_eq!(wants(&h), (some("stub/wide"), some("high")), "a level it has is kept");
    h.chat(&s, MAIN, ChatCommand::SetModel { model: some("stub/plain") });
    assert_eq!(wants(&h), (some("stub/plain"), None), "the start would be refused on a level the model lacks");
    h.send(&s, MAIN, "three");
    let host = next(&started);
    assert_eq!(picks(&host), (some("stub/plain"), None, some("plan")));
    host.say(ChatEvent::Settings(Applied { model: some("stub/wide"), effort: some("max"), mode: some("build"), ..Applied::default() }));
    let (_, _, wants) = h.hosts.admission(&s).unwrap();
    assert_eq!((wants.model, wants.effort, wants.mode), (some("stub/wide"), some("max"), some("build")), "as a terminal set it");
    host.crash();
    h.send(&s, MAIN, "four");
    assert_eq!(picks(&next(&started)), (None, None, None));
}

#[test]
fn claude_s_bypass_setting_reaches_only_claude_hosts_and_holds_from_the_next_start() {
    let bypass = (SKIP_PERMISSIONS_ENV.to_owned(), "1".to_owned());
    let (factory, started) = Factory::new();
    let mut h = Harness::with(factory, |launch, _| launch.claude_skip_permissions = true);
    h.window(MAIN);
    let (claude, agy, codex) = (h.session(Provider::Claude), h.session(Provider::Agy), h.minted(Provider::Codex));
    for (s, text) in [(&claude, "a"), (&agy, "b"), (&codex, "c")] {
        h.send(s, MAIN, text);
    }
    let [claude_host, agy_host, codex_host] = [next(&started), next(&started), next(&started)];
    assert!(claude_host.spec.env.contains(&bypass), "{:?}", claude_host.spec.env);
    assert!(claude_host.spec.permissions.auto_approve, "the driver grants what --permission-prompt-tool stdio still asks");
    for spec in [&agy_host.spec, &codex_host.spec] {
        assert!(!spec.env.iter().any(|(k, _)| k == SKIP_PERMISSIONS_ENV), "never another CLI's: {:?}", spec.env);
    }

    h.hosts.configure(|launch| launch.claude_skip_permissions = false);
    claude_host.crash();
    h.send(&claude, MAIN, "again");
    let restarted = next(&started);
    assert!(!restarted.spec.env.iter().any(|(k, _)| k == SKIP_PERMISSIONS_ENV), "turned off: {:?}", restarted.spec.env);
    assert!(!restarted.spec.permissions.auto_approve, "turned off");
}

#[test]
fn settings_chosen_before_or_while_a_host_runs_hold_for_every_later_start() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("opus".into()) });
    h.chat(&s, MAIN, ChatCommand::SetMode { mode: "plan".into() });
    let said = ChatEvent::Settings(Applied {
        model: Some("opus".into()),
        effort: None,
        mode: Some("plan".into()),
        ultracode: Some(false),
        fast: None,
    });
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
fn ultracode_chosen_before_or_while_a_claude_host_runs_holds_for_later_starts_and_agy_has_none() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.chat(&s, MAIN, ChatCommand::SetUltracode { on: true });
    let said = ChatEvent::Settings(Applied { ultracode: Some(true), ..Applied::default() });
    assert_eq!(h.chats(&s).last(), Some(&said));
    h.send(&s, MAIN, "go");
    let first = next(&started);
    assert_eq!(first.spec.ultracode, Some(true), "on the command line");
    h.chat(&s, MAIN, ChatCommand::SetUltracode { on: false });
    assert!(first.inputs().contains(&DriverInput::SetUltracode { on: false }), "the running CLI turns it off");
    first.crash();
    h.send(&s, MAIN, "again");
    assert_eq!(next(&started).spec.ultracode, Some(false), "the last choice, off over a CLI setting");

    let agy = h.session(Provider::Agy);
    h.chat(&agy, MAIN, ChatCommand::SetUltracode { on: true });
    assert_eq!(h.chats(&agy).last(), Some(&ChatEvent::Settings(Applied::default())), "Agy offers none");
    h.send(&agy, MAIN, "go");
    assert_eq!(next(&started).spec.ultracode, None);
}

#[test]
fn ultracode_the_cli_turns_off_stays_off_at_the_next_start_and_an_effort_move_clears_it() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.chat(&s, MAIN, ChatCommand::SetUltracode { on: true });
    h.send(&s, MAIN, "go");
    let first = next(&started);
    assert_eq!(first.spec.ultracode, Some(true));
    // The re-read after a typed `/effort ultracode off`: the CLI's word, never a SetUltracode through the hosts.
    first.say(ChatEvent::Settings(Applied { effort: Some("high".into()), ultracode: Some(false), ..Applied::default() }));
    h.chat(&s, MAIN, ChatCommand::Close { force: false });
    h.chat_until(&s, "the closed exit", |e| matches!(e, ChatEvent::Exit { exit } if exit.closed));
    h.send(&s, MAIN, "again");
    let second = next(&started);
    assert_eq!(second.spec.ultracode, Some(false), "the CLI's last word, not the earlier choice");

    h.chat(&s, MAIN, ChatCommand::SetUltracode { on: true });
    h.chat(&s, MAIN, ChatCommand::SetEffort { effort: Some("low".into()) });
    second.crash();
    h.send(&s, MAIN, "a level move");
    let third = next(&started);
    assert_eq!(third.spec.ultracode, Some(false), "a level move turns it off, as the CLI does");
    h.chat(&s, MAIN, ChatCommand::SetEffort { effort: Some("medium".into()) });
    h.chat(&s, MAIN, ChatCommand::SetUltracode { on: true });
    third.crash();
    h.send(&s, MAIN, "kept after the move");
    assert_eq!(next(&started).spec.ultracode, Some(true), "a toggle after the effort holds");
}

#[test]
fn a_level_set_before_any_ultracode_choice_leaves_the_clis_own_setting_alone() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.chat(&s, MAIN, ChatCommand::SetEffort { effort: Some("high".into()) });
    h.send(&s, MAIN, "go");
    let first = next(&started);
    assert_eq!(first.spec.effort.as_deref(), Some("high"));
    assert_eq!(first.spec.ultracode, None, "no ultracode override on the command line");
}

#[test]
fn an_agy_model_keeps_the_effort_and_a_leveled_id_is_its_base_at_that_level() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    h.send(&s, MAIN, "go");
    let first = next(&started);
    h.chat(&s, MAIN, ChatCommand::SetEffort { effort: Some("low".into()) });
    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("gemini-4-carbon".into()) });
    first.crash();
    h.send(&s, MAIN, "again");
    let second = next(&started);
    let spec = (second.spec.model.as_deref(), second.spec.effort.as_deref());
    assert_eq!(spec, (Some("gemini-4-carbon"), Some("low")), "a base model keeps the effort, as agy does");

    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("gemini-4-neon-high".into()) });
    second.crash();
    h.send(&s, MAIN, "once more");
    let third = next(&started);
    let spec = (third.spec.model.as_deref(), third.spec.effort.as_deref());
    assert_eq!(spec, (Some("gemini-4-neon"), Some("high")), "a leveled id stored before levels collapsed");
}

/// Agy's rows as its translator lists them: one leveled model, one with no levels, and a listed id ending in a level
/// word its label does not name.
fn agy_rows() -> ChatInfo {
    let row = |id: &str, label: &str, efforts: &[&str]| ModelChoice {
        id: id.into(),
        label: label.into(),
        efforts: efforts.iter().map(|e| (*e).to_owned()).collect(),
        ..ModelChoice::default()
    };
    let models = vec![
        row("gemini-4-neon", "Gemini 4 Neon", &["low", "high"]),
        row("gemini-pro-orchestrator-neon", "Orchestrator", &[]),
        row("odd-high", "Odd", &[]),
    ];
    ChatInfo { provider: Provider::Agy, models, ..ChatInfo::default() }
}

#[test]
fn an_agy_model_without_levels_drops_the_effort_and_a_listed_id_is_never_split() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    h.send(&s, MAIN, "go");
    let first = next(&started);
    first.say(ChatEvent::Info { info: agy_rows() });
    h.chat(&s, MAIN, ChatCommand::SetEffort { effort: Some("high".into()) });
    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("gemini-pro-orchestrator-neon".into()) });
    first.crash();
    h.send(&s, MAIN, "again");
    let second = next(&started);
    let spec = (second.spec.model.as_deref(), second.spec.effort.as_deref());
    assert_eq!(spec, (Some("gemini-pro-orchestrator-neon"), None), "Orchestrator takes no thought_level");

    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("odd-high".into()) });
    second.crash();
    h.send(&s, MAIN, "once more");
    let third = next(&started);
    assert_eq!((third.spec.model.as_deref(), third.spec.effort.as_deref()), (Some("odd-high"), None), "listed as it is");
}

#[test]
fn a_claude_model_without_levels_drops_the_effort() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "go");
    let first = next(&started);
    let haiku = ModelChoice { id: "haiku".into(), label: "Haiku".into(), efforts: Vec::new(), ..ModelChoice::default() };
    first.say(ChatEvent::Info { info: ChatInfo { models: vec![haiku], ..super::claude_info() } });
    h.chat(&s, MAIN, ChatCommand::SetEffort { effort: Some("max".into()) });
    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("haiku".into()) });
    first.crash();
    h.send(&s, MAIN, "again");
    let second = next(&started);
    assert_eq!((second.spec.model.as_deref(), second.spec.effort.as_deref()), (Some("haiku"), None), "no --effort for Haiku");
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
    let (prompt, images) = (PromptId("p-go".into()), vec![ImageAttachment { media_type: "image/png".into(), base64: "iVBO".into() }]);
    h.chat(&s, MAIN, ChatCommand::Send { prompt: prompt.clone(), text: "go".into(), images: images.clone(), mode: SendMode::Queue });
    let host = next(&started);
    host.say(ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    host.say(ChatEvent::StreamStart {
        message_id: "m1".into(),
        model: Some("opus".into()),
        effort: Some("high".into()),
        prompts: vec![prompt.clone()],
        settles_each: false,
    });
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
    let held = HeldPrompt { prompt: prompt.clone(), text: "go".into(), images, stage: PromptStage::Started };
    assert_eq!((snapshot.run, &snapshot.prompts), (RunState::Running, &vec![held]), "the prompt with the images it went out with");
    let stream = vec![
        ChatEvent::StreamStart {
            message_id: "m1".into(),
            model: Some("opus".into()),
            effort: Some("high".into()),
            prompts: Vec::new(),
            settles_each: false,
        },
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

#[test]
fn a_live_run_starts_a_host_only_in_a_scratch_folder() {
    let (factory, started) = Factory::new();
    let mut h = Harness::with(factory, |launch, dir| {
        let dir = dir.canonicalize().unwrap();
        launch.confine = Some(Scratch::new([dir.clone()], &dir.join("home"), &dir.join("cfg")));
    });
    h.window(MAIN);
    let library = h.dir.path().join("home/Library");
    std::fs::create_dir_all(&library).unwrap();
    let theirs = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap();
    h.hosts.learn(&[row(&theirs, Provider::Claude, &library)]);
    h.send(&theirs, MAIN, "a");
    let exit = h.chat_until(&theirs, "the refused start", |e| matches!(e, ChatEvent::Exit { .. }));
    let ChatEvent::Exit { exit } = exit.event else { unreachable!() };
    assert!(exit.at_start && exit.stderr_tail.iter().any(|l| l.contains("the user's own")), "{exit:?}");
    assert!(started.try_recv().is_err(), "no CLI started in ~/Library");

    let ours = h.session(Provider::Claude);
    h.send(&ours, MAIN, "b");
    assert_eq!(next(&started).spec.cwd, h.work(), "a scratch folder starts");
}
