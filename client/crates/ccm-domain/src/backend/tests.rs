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
        let event = Event::AgyProgram { found };
        assert_eq!(round_trip(&event).0, event);
    }
    let hit = super::FindHit {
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
    for read in [Ok(image), Err("too_large".to_owned())] {
        let event = Event::ImageRead { path: "/tmp/shot.png".into(), read };
        let (back, json) = round_trip(&event);
        assert_eq!((back, &json["event"]), (event, &serde_json::json!("image_read")));
    }
}
