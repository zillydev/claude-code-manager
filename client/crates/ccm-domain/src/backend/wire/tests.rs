use super::*;
use crate::{
    Provider,
    backend::{automations::*, chat::*, *},
};

fn check<T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug>(value: T) {
    let json = serde_json::to_value(&value).unwrap_or_else(|e| panic!("{e}"));
    assert!(json["type"].is_string());
    assert_eq!(serde_json::from_value::<T>(json.clone()).unwrap_or_else(|e| panic!("{json}: {e}")), value);
}

#[test]
fn every_command() {
    use Command::*;
    let id = || SessionId::new("session").unwrap_or_else(|e| panic!("{e}"));
    let s = String::new;
    for command in [
        PinMachine { target: s(), id: s() },
        SaveDevice(Default::default()),
        SaveSessions(Default::default()),
        FindOnMachine { request_id: 3, query: s(), page: 0, after: Some(0), before: None },
        ListDirs { path: s() },
        ReadAttachment { path: s() },
        WriteStashBlob { blob: s(), image: ImageAttachment { media_type: s(), base64: s() } },
        ReadStashBlob { blob: s() },
        LoadSessions,
        OpenTranscript { view: 1, session: id(), branch: None },
        CloseTranscript { view: 1 },
        NewSession { cwd: s(), ask: 2 },
        Chat { session: id(), window: s(), command: ChatCommand::Snapshot },
        Chat { session: id(), window: s(), command: ChatCommand::CloseIdle },
        GlobalFind { query: s(), page: 0 },
        Meta(MetaCommand::Load),
        Meta(MetaCommand::SetPromoted { session: id(), promoted: true }),
        Meta(MetaCommand::SetArchived { sessions: vec![id()], at_ms: Some(7) }),
        Meta(MetaCommand::SetArchived { sessions: vec![id()], at_ms: None }),
        Composer(ComposerCommand::Load),
        Composer(ComposerCommand::SetCreation { key: s(), id: Some(s()) }),
        LoadTodos,
        Todo {
            ask: 7,
            actor: Default::default(),
            command: Box::new(TodoCommand::AttachBytes { id: "abcdef".into(), name: "x.dat".into(), bytes: vec![0, 255] }),
        },
        Projects(ProjectsCommand::Load),
        Projects(ProjectsCommand::Act { ask: 9, action: ProjectAction::Archive { workspace: s(), force: true, pause: true } }),
        Automations(AutomationsCommand::Load),
        Automations(AutomationsCommand::Act { ask: 9, action: AutomationAction::Open { automation: s(), run: s() } }),
        Automations(AutomationsCommand::Runs { automation: s(), wanted: RunsWanted::Page { before: Some(3) } }),
        Automations(AutomationsCommand::Log { view: 1, follow: Some(LogAt { automation: s(), run: s(), attempt: 1, from: 0 }) }),
        MessagePreviews { session: id(), messages: vec![] },
        Fork { session: id(), at_message: s(), ask: 3 },
        RegenerateTitle { session: id(), ask: 4, automatic: false },
        Delete { sessions: vec![id()] },
        Lineage { session: id() },
        LoadSettings,
        SaveSettings(Config::default()),
        WindowOpened { key: s(), window_number: None },
        WindowListening { key: s() },
        WindowClosed { key: s() },
        WindowFocused { key: s() },
        WindowBlurred { key: s() },
        WindowShows { key: s(), session: Some(id()) },
        WindowReading { key: s(), session: id(), at_bottom: true, seen_ms: 5 },
        ClaimHosts { key: s(), sessions: vec![id()] },
        OpenUrl { url: s() },
        OpenInZed { dir: s() },
        ReadImage { path: s() },
        ReadTurnImage { key: TurnImageKey { session: id(), turn: s(), block: 0, path: s() } },
    ] {
        check(WireCommand(command));
    }
}

#[test]
fn every_event() {
    use Event::*;
    let id = || SessionId::new("session").unwrap_or_else(|e| panic!("{e}"));
    let s = String::new;
    let run = || RunView { attempts: vec![AttemptView { sessions: vec![id()], ..Default::default() }], ..Default::default() };
    for event in [
        Reattached { epoch_changed: true },
        Machine(MachineSnapshot {
            id: Some(MachineId::Local),
            label: s(),
            home: None,
            last_seen_ms: None,
            status: MachineStatus::Connecting,
        }),
        MachineEvent { machine: MachineId::Remote(s()), operation: None, payload: Box::new(WireEvent(Sessions(vec![]))) },
        DirListing {
            path: s(),
            listing: Ok(crate::DirListing {
                path: s(),
                entries: vec![DirEntry { name: s(), is_git: true, branch: Some(s()) }],
                truncated: false,
            }),
        },
        AttachmentRead { path: s(), read: Err(s()) },
        StashBlobRead { blob: s(), read: Err(s()) },
        MachineFind { request_id: 4, result: Ok(Default::default()) },
        Sessions(vec![]),
        Activity(vec![]),
        Warnings(vec![s()]),
        Tools { tools: vec![] },
        Transcript { view: 1, transcript: crate::backend::Transcript::fresh(id(), None) },
        TranscriptDelta { view: 2, delta: Default::default() },
        TranscriptFailed { view: 1, error: s() },
        SessionCreated { session: id(), cwd: s(), branch: None, ask: 1 },
        Chat(ChatEnvelope { session: id(), host: 1, seq: 2, event: ChatEvent::Snapshot { snapshot: Default::default() } }),
        SessionRekeyed { from: id(), to: id() },
        FindResults(Default::default()),
        FindRefused { errors: vec![] },
        Meta { rev: 1, doc: Default::default() },
        Composer { rev: 2, doc: Default::default() },
        Todos(Default::default()),
        TodoResult { ask: 7, outcome: TodoOutcome::Conflict { current: Box::default() } },
        Projects(Default::default()),
        ProjectAction { ask: 9, outcome: ProjectActionOutcome::Done },
        Automations(AutomationsDoc { automations: vec![AutomationView { active: Some(run()), ..Default::default() }], error: None }),
        AutomationAction { ask: 9, outcome: AutomationOutcome::Started { run: s() } },
        AutomationRuns(RunsPage { automation: s(), wanted: RunsWanted::One { run: s() }, runs: vec![run()], more: false, error: None }),
        AutomationLog(LogChunk {
            view: 1,
            at: LogAt { automation: s(), run: s(), attempt: 1, from: 0 },
            text: s(),
            next: 0,
            live: true,
            error: None,
        }),
        MessagePreviews { session: id(), previews: vec![] },
        Forked { from: id(), ask: 1, made: Ok(id()) },
        TitleRegenerated { session: id(), ask: 1, title: Ok(s()) },
        Deleted { sessions: vec![], refused: vec![], warnings: vec![] },
        Lineage { session: id(), nodes: vec![] },
        Settings(Default::default()),
        Program { provider: Provider::Claude, found: Ok(s()) },
        ProviderInfo { info: Default::default() },
        OpenSession { window: None, session: id() },
        LinkRefused { url: s(), reason: s() },
        ImageRead { path: s(), read: Err(s()) },
        TurnImageRead { key: TurnImageKey { session: id(), turn: s(), block: 0, path: s() }, read: Err(s()) },
        Failed { what: s(), error: s() },
    ] {
        check(WireEvent(event));
    }
}

#[test]
fn frames_and_machine_states() {
    let session = SessionId::new("one").unwrap_or_else(|e| panic!("{e}"));
    for frame in [
        ClientFrame::Hello(Hello { protocol_min: PROTOCOL, protocol_max: PROTOCOL, build_id: String::new() }),
        ClientFrame::Attach(Attach::default()),
        ClientFrame::Ping(12),
        ClientFrame::Barrier { op_id: 9 },
        ClientFrame::Command { op_id: 7, command: Box::new(WireCommand(Command::LoadSettings)) },
        ClientFrame::AckReturned { session: session.clone(), prompts: vec![PromptId("p".into())] },
        ClientFrame::StopSessions { op_id: 3, sessions: vec![session] },
        ClientFrame::Detach,
    ] {
        check(frame)
    }
    let welcome = Welcome {
        protocol: PROTOCOL,
        machine_id: "id".into(),
        daemon_epoch: "epoch".into(),
        client_id: 5,
        server_now_ms: 10,
        build_id: String::new(),
        home: String::new(),
        os: String::new(),
        capabilities: vec![],
        config_dir: String::new(),
        status_file: String::new(),
    };
    for frame in [
        ServerFrame::Welcome(welcome),
        ServerFrame::Pong(12),
        ServerFrame::Viewed(Default::default()),
        ServerFrame::Ack { op_id: 1 },
        ServerFrame::Error { op_id: None, message: "bad".into() },
        ServerFrame::Detached,
    ] {
        check(frame)
    }
    for event in [
        Event::Meta { rev: 4, doc: Default::default() },
        Event::Composer { rev: 4, doc: Default::default() },
        Event::Settings(Default::default()),
    ] {
        check(ServerFrame::Event {
            operation: Some(Operation { daemon_epoch: "epoch".into(), origin_client: 5, op_id: 9, rev: 4 }),
            event: Box::new(WireEvent(event)),
        });
    }
    for status in [
        MachineStatus::Connecting,
        MachineStatus::Connected {
            rtt_ms: 8,
            build_id: String::new(),
            home: String::new(),
            os: String::new(),
            clock_offset_ms: -30,
            capabilities: vec![PROMPT_STASH.into()],
        },
        MachineStatus::Reconnecting { since_ms: 4, attempt: 2 },
        MachineStatus::Offline { last_seen_ms: None, reason: "offline".into() },
    ] {
        check(status)
    }
    use MachineErrorKind::*;
    for kind in [Auth, NoCcm, Incompatible, IdentityMismatch, Unreachable] {
        check(MachineStatus::Error { kind, message: "failure".into() })
    }
}

#[test]
fn an_older_desktops_attach_declares_no_capabilities() {
    let older: Attach = serde_json::from_str(r#"{"local_preferences":true,"views":[]}"#).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(older.capabilities, Vec::<String>::new());
    assert_eq!(desktop_capabilities(), [USAGE, MEDIA_SNAPSHOTS, PROJECTS, TODOS, READ_AT_BOTTOM, AUTOMATIONS, OPENCODE]);
}

#[test]
fn opencodes_settings_are_left_out_until_they_are_changed() {
    let default = serde_json::to_string(&Config::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(!default.contains("opencode"), "an older desktop is sent these: {default}");
    let mut config = Config::default();
    config.sessions.opencode.auto_approve = false;
    check(WireEvent(Event::Settings(config.clone())));
    config.sessions.opencode.binary_path = "/opt/opencode".into();
    assert_eq!(serde_json::json!(config)["sessions"]["opencode"], serde_json::json!({"autoApprove": false, "binaryPath": "/opt/opencode"}));
    check(WireEvent(Event::Settings(config)));
}

#[test]
fn older_daemons_omit_worker_fields() -> serde_json::Result<()> {
    let row = crate::appearance::testkit::row("child", Default::default());
    let json = serde_json::to_value(&row)?;
    assert!(json.get("spawned_by").is_none());
    assert_eq!(serde_json::from_value::<SessionRow>(json)?.spawned_by, None);
    let old = serde_json::json!({"session": "child", "state": "awaiting_input", "phase": HostPhase::Live, "window": null});
    let mut activity = serde_json::from_value::<SessionActivity>(old.clone())?;
    assert_eq!(activity.waiting_since_ms, None);
    assert_eq!(serde_json::to_value(&activity)?, old);
    activity.waiting_since_ms = Some(42);
    check(WireEvent(Event::Activity(vec![activity])));
    check(WireEvent(Event::Sessions(vec![SessionRow { spawned_by: Some(crate::appearance::testkit::sid("parent")), ..row.clone() }])));
    let json = serde_json::to_value(&row)?;
    assert!(json.get("automation").is_none());
    let run = Some(SessionRun { id: "run".into(), number: 14, attempt: 1 });
    check(WireEvent(Event::Sessions(vec![SessionRow { automation: Some(SessionAutomation { id: "a".into(), run }), ..row.clone() }])));
    let meta: meta::SessionMeta = serde_json::from_str("{}")?;
    assert!(!meta.promoted && meta.archived_at_ms.is_none());
    assert_eq!(serde_json::to_string(&meta)?, "{}");
    Ok(())
}
