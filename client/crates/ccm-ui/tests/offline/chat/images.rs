//! Images into a prompt, onto the CLI's stdin: one pasted into the box (a clipboard image, as a screenshot copies) and
//! one dropped from a file, each a chip over the field, go out as image blocks beside the text; an image alone goes
//! out with no text.

use std::path::PathBuf;

use base64::Engine;
use rune::{ClipboardContent, ClipboardImage};
use serde_json::Value;

use super::{HOSTED, enter, hosting};
use crate::support::{Seed, TestApp, elements, rect, settle, type_text};

/// A 48×32 checkerboard PNG.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAADAAAAAgCAIAAADbtmxLAAAAR0lEQVR42mOIWPYfK6p73o4V0Vo9w6iDRh006qAR56CBshiX+lEHjTpo1EEjz0GjJfWog0YdNOqg0fbQaNUx6qBRB41wBwEA7O67prJEjSgAAAAASUVORK5CYII=";

pub fn paste(app: &mut TestApp, side: u32) {
    let pixels: Vec<u8> = (0..side * side).flat_map(|i| if i % 2 == 0 { [255, 255, 255, 255] } else { [0, 0, 0, 255] }).collect();
    let Some(image) = ClipboardImage::from_rgba(side, side, &pixels) else { panic!("a {side}×{side} image") };
    app.rt.paste_content(ClipboardContent::default().with_image(image));
}

pub fn attached(app: &mut TestApp, n: usize) {
    app.pump_until(&format!("{n} attached"), |rt| rt.state.chat.attachments.len() == n);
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

    let shot: PathBuf = app.root.join("shot.png");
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
    assert!(app.rt.state.chat.attachments.is_empty(), "the chips went with it");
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
