//! Images into a prompt, onto the CLI's stdin: one pasted into the box (a clipboard image, as a screenshot copies) and
//! one dropped from a file, each a chip over the field, go out as image blocks beside the text; an image alone goes
//! out with no text, its live row draws no empty bubble, and mid-turn Enter steers and ⌃Enter interrupts with it.

use std::path::PathBuf;

use base64::Engine;
use ccm_ui::WindowShell;
use ccm_ui::state::transcript::RowKind;
use ccm_ui::state::transcript::live::LiveRow;
use rune::{ClipboardContent, ClipboardImage, Runtime};
use serde_json::Value;

use ccm_domain::SessionState::Running;

use super::{HOSTED, enter, hosting, sent, show};
use crate::support::{BEFORE_RUNNING, INTERRUPT, Replay, Seed, TestApp, elements, press, rect, settle, type_text};

/// A 48×32 checkerboard PNG.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAADAAAAAgCAIAAADbtmxLAAAAR0lEQVR42mOIWPYfK6p73o4V0Vo9w6iDRh006qAR56CBshiX+lEHjTpo1EEjz0GjJfWog0YdNOqg0fbQaNUx6qBRB41wBwEA7O67prJEjSgAAAAASUVORK5CYII=";

pub fn paste(app: &mut TestApp, side: u32) {
    let pixels: Vec<u8> = (0..side * side).flat_map(|i| if i % 2 == 0 { [255, 255, 255, 255] } else { [0, 0, 0, 255] }).collect();
    let Some(image) = ClipboardImage::from_rgba(side, side, &pixels) else { panic!("a {side}×{side} image") };
    app.rt.paste_content(ClipboardContent::default().with_image(image));
}

pub fn attached(app: &mut TestApp, n: usize) {
    app.pump_until(&format!("{n} attached"), |rt| rt.state.session().chat.attachments.len() == n);
}

/// The content of each prompt the CLI was sent, as written to its stdin, once the first one is there.
fn prompts(app: &mut TestApp) -> Vec<Value> {
    let sent = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.wire(HOSTED).contains("\"type\":\"user\""));
    assert!(sent, "a prompt reached the CLI: {}", app.wire(HOSTED));
    app.barrier(HOSTED);
    let lines = app.wire(HOSTED);
    lines
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["type"] == "user")
        .map(|v| v["message"]["content"].clone())
        .collect()
}

/// The image blocks of a prompt's content: (media type, base64).
fn images(content: &Value) -> Vec<(String, String)> {
    let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
    let image = |b: &Value| -> Option<(String, String)> {
        if b["type"] != "image" {
            return None;
        }
        Some((b["source"]["media_type"].as_str()?.to_owned(), b["source"]["data"].as_str()?.to_owned()))
    };
    blocks.iter().filter_map(image).collect()
}

fn text(content: &Value) -> String {
    let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
    blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect()
}

#[test]
fn a_pasted_and_a_dropped_image_go_out_with_the_prompt() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");
    paste(&mut app, 4);
    attached(&mut app, 1);
    assert_eq!(super::box_text(&app.rt), "", "the image did not paste as text");

    let dir = tempfile::TempDir::new().unwrap_or_else(|e| panic!("{e}"));
    let shot: PathBuf = dir.path().join("shot.png");
    let bytes = base64::engine::general_purpose::STANDARD.decode(PNG).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(&shot, bytes).unwrap_or_else(|e| panic!("{}: {e}", shot.display()));
    let [x, y, w, h] = rect(&app.rt, "composer-box");
    app.rt.drop_files(vec![shot], Some((x + w / 2.0, y + h / 2.0)));
    attached(&mut app, 2);
    settle(&mut app.rt);
    assert!(elements(&app.rt).has("attachment-0") && elements(&app.rt).has("attachment-1"), "a chip each");

    type_text(&mut app.rt, "What is on these?");
    enter(&mut app.rt);
    let sent = prompts(&mut app);
    let [content] = sent.as_slice() else { panic!("one prompt: {sent:?}") };
    assert_eq!(text(content), "What is on these?");
    let got = images(content);
    let types: Vec<&str> = got.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(types, ["image/png", "image/png"], "the paste, then the drop");
    assert_eq!(got[1].1, PNG, "the dropped file's own bytes");
    assert!(app.rt.state.session().chat.attachments.is_empty(), "the chips went with it");
}

/// A file dropped again after it was overwritten at the same path attaches as it is now, not as its earlier read.
#[test]
fn a_file_overwritten_since_its_last_drop_attaches_as_it_is_now() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");
    let dir = tempfile::TempDir::new().unwrap_or_else(|e| panic!("{e}"));
    let shot: PathBuf = dir.path().join("shot.png");
    let [x, y, w, h] = rect(&app.rt, "composer-box");
    let drop_shot = |app: &mut TestApp, bytes: Vec<u8>| {
        std::fs::write(&shot, &bytes).unwrap_or_else(|e| panic!("{}: {e}", shot.display()));
        app.rt.drop_files(vec![shot.clone()], Some((x + w / 2.0, y + h / 2.0)));
        attached(app, 1);
        let image = app.rt.state.session().chat.attachments[0].image.clone();
        app.rt.update(|s, _| s.session_mut().remove_attachment(0));
        (image.base64, base64::engine::general_purpose::STANDARD.encode(bytes))
    };
    let (first, written) = drop_shot(&mut app, crate::test_app::screenshots::png(48, 32, 0));
    assert_eq!(first, written, "the first drop attaches the file's bytes");
    let (again, written) = drop_shot(&mut app, crate::test_app::screenshots::png(48, 32, 1));
    assert_eq!(again, written, "the second drop attaches the overwritten file, not the first read");
}

#[test]
fn an_image_alone_draws_its_live_prompt_with_no_empty_bubble() {
    let mut app = Seed::new().replay(HOSTED, Replay::new("claude-wire/turn-reply").hold("running", BEFORE_RUNNING)).start();
    show(&mut app, HOSTED);
    paste(&mut app, 2);
    attached(&mut app, 1);
    enter(&mut app.rt);
    app.hold("running");
    let live_prompt = |rt: &Runtime<WindowShell>| {
        let tv = rt.state.session().transcript_view();
        tv.live_rows().iter().find(|r| matches!(r.kind, RowKind::Live(LiveRow::Prompt { .. }))).map(|r| r.key.clone())
    };
    app.pump_until("the prompt drawn live", |rt| live_prompt(rt).is_some());
    settle(&mut app.rt);
    let Some(row) = live_prompt(&app.rt) else { panic!("no live prompt") };
    let all = app.rt.elements();
    let Some(at) = all.iter().find(|e| !e.exiting && e.key.as_deref() == Some(row.as_str())) else { panic!("{row} is not drawn") };
    let inside = format!("{}/", at.path);
    let images = all.iter().filter(|e| !e.exiting && e.path.starts_with(&inside) && e.key.as_deref() == Some("image-0"));
    assert_eq!(images.count(), 1, "the sent image stays visible on the live prompt");
    let bubble = all.iter().find(|e| !e.exiting && e.path.starts_with(&inside) && e.key.as_deref() == Some("bubble"));
    assert!(bubble.is_none(), "the live image-only prompt draws no empty bubble: {:?}", bubble.map(|b| b.rect));
}

#[test]
fn an_image_alone_goes_out_with_no_text() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");
    paste(&mut app, 2);
    attached(&mut app, 1);
    enter(&mut app.rt);
    let sent = prompts(&mut app);
    let [content] = sent.as_slice() else { panic!("one prompt: {sent:?}") };
    assert_eq!((text(content).as_str(), images(content).len()), ("", 1), "{content}");
}

/// An image alone is something to send: Enter steers the running turn with it, and ⌃Enter interrupts the turn for it
/// rather than taking it for an empty box's Send now; neither leaves it on the box.
#[test]
fn an_image_alone_steers_with_enter_and_interrupts_with_ctrl_enter() {
    let mut app = sent(Seed::new(), Replay::new("claude-wire/queue-withdraw"), "Count to three hundred.", Running);
    paste(&mut app, 2);
    attached(&mut app, 1);
    enter(&mut app.rt);
    app.pump_until("the steer on the wire", |_| true);
    let steered = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.wire(HOSTED).matches("\"type\":\"user\"").count() == 2);
    assert!(steered, "the image went as a steer: {}", app.wire(HOSTED));
    assert!(app.rt.state.session().chat.attachments.is_empty(), "the image left the box");

    paste(&mut app, 2);
    attached(&mut app, 1);
    press(&mut app.rt, rune::Key::Enter, rune::Mods { ctrl: true, ..rune::Mods::default() });
    let stopped = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.wire(HOSTED).contains(INTERRUPT));
    assert!(stopped, "⌃Enter stopped the turn for it: {}", app.wire(HOSTED));
    assert!(app.rt.state.session().chat.attachments.is_empty(), "the image left the box");
    let rows = app.rt.state.session().chat_queued();
    assert!(rows.iter().any(|q| q.text.is_empty() && q.sending), "held for after the stop: {rows:?}");
}

#[test]
fn the_encoded_send_limit_preserves_the_draft_and_all_attachments() {
    let mut app = hosting(Seed::new(), "claude-wire/turn-reply");
    let mut bytes = base64::engine::general_purpose::STANDARD.decode(PNG).unwrap_or_else(|e| panic!("{e}"));
    bytes.resize(12 * 1024 * 1024, 0);
    let dir = tempfile::TempDir::new().unwrap_or_else(|e| panic!("{e}"));
    let files: Vec<_> = ["first.png", "second.png"]
        .map(|name| {
            let path = dir.path().join(name);
            std::fs::write(&path, &bytes).unwrap_or_else(|e| panic!("{e}"));
            path
        })
        .into();
    let [x, y, w, h] = rect(&app.rt, "composer-box");
    app.rt.drop_files(files, Some((x + w / 2., y + h / 2.)));
    attached(&mut app, 2);
    type_text(&mut app.rt, "keep this draft");
    enter(&mut app.rt);
    assert_eq!(super::box_text(&app.rt), "keep this draft");
    assert_eq!(app.rt.state.session().chat.attachments.len(), 2);
    assert!(elements(&app.rt).texts_under("chat-line").iter().any(|t| t.contains("32 MiB")));
    assert!(app.backend.pgid(&app.sid(HOSTED)).is_none());
}
