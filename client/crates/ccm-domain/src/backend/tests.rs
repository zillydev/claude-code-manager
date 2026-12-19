//! The wire shapes survive JSON: what a later transport between the UI and the backend would carry.

use super::{Command, Event, MessagePreview};
use crate::session::SessionId;

fn sid(raw: &str) -> SessionId {
    SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"))
}

fn round_trip<T: serde::Serialize + serde::de::DeserializeOwned>(value: &T) -> (T, serde_json::Value) {
    let json = serde_json::to_value(value).unwrap_or_else(|e| panic!("serialize: {e}"));
    let back = serde_json::from_value(json.clone()).unwrap_or_else(|e| panic!("deserialize {json}: {e}"));
    (back, json)
}

#[test]
fn message_previews_round_trip_tagged_in_snake_case() {
    let session = sid("0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10");
    let command = Command::MessagePreviews { session: session.clone(), messages: vec!["m-1".into(), "m-2".into()] };
    let (back, json) = round_trip(&command);
    assert_eq!(back, command);
    assert_eq!(json["cmd"], "message_previews");
    assert_eq!(json["messages"][1], "m-2");

    let previews = vec![
        MessagePreview { message_uuid: "m-1".into(), role: Some("user".into()), text: "Fix the test".into(), at_ms: Some(1_700) },
        MessagePreview { message_uuid: "m-2".into(), role: None, text: "Read store.rs".into(), at_ms: None },
    ];
    let event = Event::MessagePreviews { session, previews };
    let (back, json) = round_trip(&event);
    assert_eq!(back, event);
    assert_eq!(json["event"], "message_previews");
    assert_eq!(json["previews"][0]["message_uuid"], "m-1");
    assert!(json["previews"][1]["role"].is_null());
}

#[test]
fn tools_agy_program_and_find_hits_round_trip() {
    let tools = Event::Tools { tools: vec![("Bash".into(), 7), ("Read".into(), 2)] };
    let (back, json) = round_trip(&tools);
    assert_eq!((back, &json["event"]), (tools, &serde_json::json!("tools")));
    for found in [Ok("/usr/local/bin/agy".to_owned()), Err("couldn't find the `agy` executable".to_owned())] {
        let event = Event::Program { provider: crate::Provider::Agy, found };
        assert_eq!(round_trip(&event).0, event);
    }
    let codex = Event::Program { provider: crate::Provider::Codex, found: Ok("/opt/homebrew/bin/codex".into()) };
    assert_eq!(round_trip(&codex).1["provider"], "codex");
    let hit = super::FindHit {
        machine: Default::default(),
        session: sid("0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10"),
        message_uuid: "m".into(),
        role: "assistant".into(),
        at_ms: None,
        snippet: "a cookie … the cookie".into(),
        ranges: vec![(2, 8), (19, 25)],
        match_count: 3,
    };
    let (back, json) = round_trip(&hit);
    assert_eq!((back, &json["match_count"]), (hit, &serde_json::json!(3)));
}

#[test]
fn an_image_read_round_trips_with_its_bytes_or_its_reason() {
    let command = Command::ReadImage { path: "~/shots/after.png".into() };
    let (back, json) = round_trip(&command);
    assert_eq!((back, &json["cmd"]), (command, &serde_json::json!("read_image")));
    let image = super::chat::ImageAttachment { media_type: "image/png".into(), base64: "iVBORw0KGgo=".into() };
    for read in [Ok(image.clone()), Err("too_large".to_owned())] {
        let event = Event::ImageRead { path: "/tmp/shot.png".into(), read };
        let (back, json) = round_trip(&event);
        assert_eq!((back, &json["event"]), (event, &serde_json::json!("image_read")));
    }
    let key = super::TurnImageKey { session: sid("s1"), turn: "a1".into(), block: 2, path: "/tmp/shot.png".into() };
    let cmd = Command::ReadTurnImage { key: key.clone() };
    let (back, json) = round_trip(&cmd);
    assert_eq!((back, &json["cmd"]), (cmd, &serde_json::json!("read_turn_image")));
    for source in [super::ImageSource::Live, super::ImageSource::Archived, super::ImageSource::Snapshot] {
        let event = Event::TurnImageRead { key: key.clone(), read: Ok(super::TurnImage { image: image.clone(), source }) };
        let (back, json) = round_trip(&event);
        assert_eq!((back, &json["event"]), (event, &serde_json::json!("turn_image_read")));
    }
}

#[test]
fn the_chat_pane_fields_round_trip_and_an_older_document_reads_with_them_defaulted() {
    use super::chat::{
        Activity, Applied, BackgroundTask, BackgroundTaskKind, BackgroundTaskRelation, ChatSnapshot, HostExit, PromptId, TurnEnd,
        TurnFailure, TurnOutcome,
    };

    let activity = Activity {
        label: Some("retrying".into()),
        since_ms: Some(5),
        retry: Some((2, 10)),
        tokens: Some(9),
        turn_since_ms: Some(1),
        ended: Some(TurnEnd { outcome: TurnOutcome::Stopped, took_ms: 4 }),
        retry_cause: Some("server".into()),
        retry_at_ms: Some(30_005),
        background: 2,
        background_tasks: vec![BackgroundTask {
            id: "b1".into(),
            kind: BackgroundTaskKind::Timer,
            title: "Every 5m · check CI".into(),
            detail: Some("*/5 * * * *".into()),
            started_at_ms: Some(3),
            relation: BackgroundTaskRelation::Daemon,
            can_stop: false,
            tool_use_id: Some("call_1".into()),
        }],
    };
    let exit = HostExit {
        code: Some(134),
        stderr_tail: vec!["abort".into()],
        closed: false,
        at_start: false,
        during_turn: true,
        spawn_failed: false,
    };
    let settings = Applied { model: Some("opus".into()), effort: Some("high".into()), mode: None, ultracode: Some(true), fast: None };
    let snapshot = ChatSnapshot {
        activity,
        exit: Some(exit),
        returned: 2,
        withdrawable: vec![PromptId("p2".into())],
        settings,
        ..ChatSnapshot::default()
    };
    let (back, json) = round_trip(&snapshot);
    assert_eq!(back, snapshot);
    assert_eq!(json["activity"]["ended"], serde_json::json!({"outcome": "stopped", "took_ms": 4}));

    let older: ChatSnapshot = serde_json::from_value(serde_json::json!({
        "phase": "live", "run": "idle", "prompts": [], "requests": [], "stream": [],
        "activity": {"label": null, "since_ms": null, "retry": null, "tokens": null},
        "failure": {"kind": "rate_limit", "status": 429, "message": "m", "resets_at": null, "action_url": null, "prompts": ["p1"]},
        "settings": [null, null, null], "info": null
    }))
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((older.exit, older.returned, older.withdrawable.len(), older.activity), (None, 0, 0, Activity::default()));
    assert_eq!(older.settings, Applied::default(), "the older (model, effort, mode) triple reads with no ultracode");
    assert_eq!(older.failure.map(|f: TurnFailure| (f.texts, f.stop_reason, f.limit)), Some((Vec::new(), None, None)));
    let created: Event = serde_json::from_value(serde_json::json!({
        "event": "session_created", "session": "0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10", "cwd": "/w"
    }))
    .unwrap_or_else(|e| panic!("{e}"));
    let want = Event::SessionCreated { session: sid("0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10"), cwd: "/w".into(), branch: None, ask: 0 };
    assert_eq!(created, want);
}

#[test]
fn a_new_session_names_no_provider_until_set_provider_does() {
    use super::chat::ChatCommand;
    use crate::session::Provider;

    let command = Command::NewSession { cwd: "/w".into(), ask: 3 };
    let (back, json) = round_trip(&command);
    assert_eq!((back, &json["cmd"], json.get("provider")), (command, &serde_json::json!("new_session"), None));
    let created = Event::SessionCreated {
        session: sid("0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10"),
        cwd: "/w".into(),
        branch: Some("main".into()),
        ask: 3,
    };
    let (back, json) = round_trip(&created);
    assert_eq!((back, &json["event"], json.get("provider")), (created, &serde_json::json!("session_created"), None));

    let set = ChatCommand::SetProvider { provider: Provider::Agy };
    let (back, json) = round_trip(&set);
    assert_eq!((back, json), (set, serde_json::json!({"op": "set_provider", "provider": "agy"})));

    let fresh = super::Transcript::fresh(sid("0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10"), None);
    let (back, json) = round_trip(&fresh);
    assert_eq!((back, &json["provider"]), (fresh, &serde_json::Value::Null));
}

#[test]
fn a_provider_info_round_trips_tagged_in_snake_case() {
    use super::chat::{ChatInfo, ModelChoice};
    let model = ModelChoice {
        id: "gemini-4-neon-high".into(),
        label: "Gemini 4 Neon (High)".into(),
        efforts: Vec::new(),
        description: None,
        resolved: None,
        default_effort: None,
        fast_description: None,
        default_fast: None,
    };
    let event = Event::ProviderInfo { info: ChatInfo { provider: crate::Provider::Agy, models: vec![model], ..ChatInfo::default() } };
    let (back, json) = round_trip(&event);
    assert_eq!(back, event);
    assert_eq!(
        (&json["event"], &json["info"]["models"][0]["id"]),
        (&serde_json::json!("provider_info"), &serde_json::json!("gemini-4-neon-high"))
    );
}

#[test]
fn probed_models_fill_only_an_empty_cache() {
    use super::chat::{ChatInfo, ModelChoice};
    let model = |id: &str| ModelChoice {
        id: id.into(),
        label: id.into(),
        efforts: Vec::new(),
        description: None,
        resolved: None,
        default_effort: None,
        fast_description: None,
        default_fast: None,
    };
    let probed =
        ChatInfo { models: vec![model("probed")], session: Some(sid("0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10")), ..ChatInfo::default() };
    let reported = ChatInfo { models: vec![model("reported")], ..ChatInfo::default() };
    assert_eq!(ChatInfo::with_probed(Some(&reported), probed.clone()), None, "a CLI's own list stays");

    let modes = ChatInfo { version: Some("1.5.23".into()), modes: vec!["plan".into()], ..ChatInfo::default() };
    let filled = ChatInfo::with_probed(Some(&modes), probed.clone()).unwrap_or_else(|| panic!("an empty list is filled"));
    assert_eq!((filled.models, filled.modes, filled.version, filled.session), (vec![model("probed")], modes.modes, modes.version, None));

    let defaulted = ChatInfo { default_model: Some("cached".into()), ..ChatInfo::default() };
    let kept = ChatInfo::with_probed(Some(&defaulted), probed.clone()).and_then(|i| i.default_model);
    assert_eq!(kept.as_deref(), Some("cached"), "a probe that names no default keeps the cached one");
    let named = ChatInfo { default_model: Some("named".into()), ..probed.clone() };
    let taken = ChatInfo::with_probed(Some(&defaulted), named).and_then(|i| i.default_model);
    assert_eq!(taken.as_deref(), Some("named"), "a probe's named default comes with its list");

    let fresh = ChatInfo::with_probed(None, probed.clone()).unwrap_or_else(|| panic!("nothing cached takes the probe"));
    assert_eq!(fresh, ChatInfo { session: None, ..probed });
}
