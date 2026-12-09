//! The transcript keeps everything core's render draws, on open and in the tail alike: a prompt's pasted images, the
//! images a tool returned, the files a shell command changed, and who sent a peer message.

use std::collections::BTreeMap;
use std::path::Path;

use ccm_core::store::{SessionFile, Tail};
use ccm_domain::Provider;
use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::transcript::{Block, PeerKind, ToolResult, Transcript, TranscriptDelta, Turn, TurnKind};
use claude_code_manager_core::session::render::{RenderedBlock, RenderedImage, RenderedTurn, render_session};
use claude_code_manager_core::store::open_session;
use serde_json::{Value, json};

use super::{RICH_ID, append, line, reply, store, temp, text_reply, write_session};
use crate::sid;

const PNG: &str = "iVBORw0KGgoAAAANSUhEUg==";
const JPEG: &str = "/9j/4AAQSkZJRgABAQ==";

/// A prompt with a pasted screenshot, a tool that returns an image, a `sed` whose result records the file it changed
/// (and two it left out), a reply, and a teammate's idle notice.
fn lines() -> Vec<String> {
    let prompt = json!([
        { "type": "text", "text": "What is on screen?" },
        { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": PNG } },
    ]);
    let shot = json!([{ "type": "tool_use", "id": "toolu_shot", "name": "mcp__browser__screenshot", "input": {} }]);
    let shown = json!([{ "type": "tool_result", "tool_use_id": "toolu_shot", "content": [
        { "type": "text", "text": "Captured" },
        { "type": "image", "source": { "type": "base64", "media_type": "image/jpeg", "data": JPEG } },
    ] }]);
    let sed = json!([{ "type": "tool_use", "id": "toolu_sed", "name": "Bash", "input": { "command": "sed -i '' s/a/b/ x.md" } }]);
    let edited = json!([{ "type": "tool_result", "tool_use_id": "toolu_sed", "content": "", "is_error": false }]);
    let hunk = json!({ "oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 2, "lines": ["-a", "+b", "+c"] });
    let diff = json!({ "stdout": "", "stderr": "", "interrupted": false, "bashEditDiff": {
        "files": [{ "filePath": "/repo/x.md", "hunks": [hunk] }],
        "moreFiles": 2,
    } });
    let peer = "Another Claude session sent a message:\n<teammate-message teammate_id=\"greeter\" color=\"blue\">\n\
                {\"type\":\"idle_notification\",\"from\":\"greeter\",\"result\":\"HELLO\"}\n</teammate-message>";
    let user = |content: Value| json!({ "type": "user", "message": { "role": "user", "content": content } });
    let mut edited = user(edited);
    edited["toolUseResult"] = diff;
    vec![
        line(user(prompt), RICH_ID, 1, None, 0),
        line(reply("msg_1", shot), RICH_ID, 2, Some(1), 1),
        line(user(shown), RICH_ID, 3, Some(2), 2),
        line(reply("msg_2", sed), RICH_ID, 4, Some(3), 3),
        line(edited, RICH_ID, 5, Some(4), 4),
        line(text_reply("msg_3", "Done."), RICH_ID, 6, Some(5), 5),
        line(user(json!(peer)), RICH_ID, 7, Some(6), 6),
    ]
}

fn file(path: &Path) -> SessionFile {
    SessionFile { id: sid(RICH_ID), provider: Provider::Claude, path: path.to_path_buf(), project: "app".to_owned() }
}

fn images(images: &[RenderedImage]) -> Vec<ImageAttachment> {
    images.iter().map(|i| ImageAttachment { media_type: i.media_type.clone(), base64: i.data.clone() }).collect()
}

/// What core's render draws of `turns`: each prompt's images, each call's result, each peer message.
fn drawn(turns: &[RenderedTurn]) -> (Vec<Vec<ImageAttachment>>, BTreeMap<String, Value>, Vec<Value>) {
    let (mut prompts, mut results, mut peers) = (Vec::new(), BTreeMap::new(), Vec::new());
    for t in turns {
        match t {
            RenderedTurn::User { images: i, .. } => prompts.push(images(i)),
            RenderedTurn::Assistant { blocks, .. } => {
                for b in blocks {
                    if let RenderedBlock::ToolCall { id, result: Some(r), .. } = b {
                        let changes = serde_json::to_value(&r.file_changes).unwrap_or_else(|e| panic!("{e}"));
                        results.insert(id.clone(), json!([r.text, r.is_error, serde_json::to_value(images(&r.images)).ok(), changes]));
                    }
                }
            }
            RenderedTurn::PeerMessage { kind, from, color, tag, body, .. } => peers.push(json!([kind, from, color, tag, body])),
            _ => {}
        }
    }
    (prompts, results, peers)
}

/// The same, read off the domain's transcript.
fn shown(turns: &[Turn]) -> (Vec<Vec<ImageAttachment>>, BTreeMap<String, Value>, Vec<Value>) {
    let (mut prompts, mut results, mut peers) = (Vec::new(), BTreeMap::new(), Vec::new());
    for t in turns {
        match &t.kind {
            TurnKind::User { images, .. } => prompts.push(images.clone()),
            TurnKind::Assistant { blocks, .. } => {
                for b in blocks {
                    if let Block::ToolCall { id, result: Some(r), .. } = b {
                        results.insert(id.clone(), result_value(r));
                    }
                }
            }
            TurnKind::PeerMessage { kind, from, color, tag, text } => peers.push(json!([kind, from, color, tag, text])),
            _ => {}
        }
    }
    (prompts, results, peers)
}

fn result_value(r: &ToolResult) -> Value {
    let changes = serde_json::to_value(&r.file_changes).unwrap_or_else(|e| panic!("{e}"));
    json!([r.text, r.is_error, serde_json::to_value(&r.images).ok(), changes])
}

#[test]
fn an_open_transcript_keeps_what_cores_render_draws() {
    let (_tmp, root) = temp();
    let path = write_session(&root, "-work-app", RICH_ID, &lines().concat());
    let t: Transcript =
        store(None, None).open(&file(&path), None, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("open: {e}")).transcript;
    let session = open_session(path.clone(), "app".to_owned()).unwrap_or_else(|e| panic!("core: {e:#}"));
    let want = drawn(&render_session(&session).turns);
    assert_eq!(shown(&t.turns), want);

    let (prompts, results, peers) = want;
    assert_eq!(prompts[0], [ImageAttachment { media_type: "image/png".into(), base64: PNG.into() }], "the fixture holds each kind");
    assert_eq!(results["toolu_shot"][2], json!([{ "media_type": "image/jpeg", "base64": JPEG }]));
    assert_eq!(results["toolu_sed"][3]["more"], json!(2));
    assert_eq!(results["toolu_sed"][3]["files"][0]["hunks"][0]["lines"], json!(["-a", "+b", "+c"]));
    assert_eq!(peers, [json!([PeerKind::Teammate, "greeter", "blue", "idle", "HELLO"])]);
}

#[test]
fn results_the_tail_settles_keep_their_images_and_file_changes() {
    let (_tmp, root) = temp();
    let all = lines();
    let path = write_session(&root, "-work-app", RICH_ID, &all[..2].concat());
    let opened = store(None, None).open(&file(&path), None, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("open: {e}"));
    let mut tail: Tail = opened.tail.unwrap_or_else(|| panic!("the live branch has a tail"));
    let mut step = |text: &str| -> TranscriptDelta {
        append(&path, text);
        tail.step(ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("step: {e}")).unwrap_or_else(|| panic!("a delta"))
    };
    let shot = step(&all[2]);
    step(&all[3]);
    let sed = step(&all[4]);

    let session = open_session(path.clone(), "app".to_owned()).unwrap_or_else(|e| panic!("core: {e:#}"));
    let (_, want, _) = drawn(&render_session(&session).turns);
    let settled = |d: &TranscriptDelta, id: &str| d.results.iter().find(|r| r.tool_id == id).map(result_value);
    assert_eq!(settled(&shot, "toolu_shot").as_ref(), Some(&want["toolu_shot"]), "{shot:#?}");
    assert_eq!(settled(&sed, "toolu_sed").as_ref(), Some(&want["toolu_sed"]), "{sed:#?}");
    assert!(want["toolu_sed"][3].is_object() && want["toolu_shot"][2] != json!([]), "{want:#?}");
}
