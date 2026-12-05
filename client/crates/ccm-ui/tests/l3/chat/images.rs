//! Images into a prompt: one pasted into the box (a clipboard image, as a screenshot copies) and one dropped from a
//! file, each a chip over the field, go out in the `Send` beside the text; an image alone sends with no text; ⌘V with
//! nothing focused attaches a clipboard image to the box too.

use std::path::PathBuf;
use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_domain::backend::chat::{ChatCommand, ImageAttachment};
use rune::{ClipboardContent, ClipboardImage};

use super::{PNG, SHOT, attached, clipboard};
use super::{box_text, chats, enter, show};
use crate::support::{cmd, data, elements, focused, rect, runtime, runtime_on, settle, sid, type_text};
use crate::transcript::first_idle;

fn sent_images(backend: &FakeBackend) -> Vec<(String, Vec<ImageAttachment>)> {
    chats(backend)
        .into_iter()
        .filter_map(|(_, c)| if let ChatCommand::Send { text, images, .. } = c { Some((text, images)) } else { None })
        .collect()
}

#[test]
fn a_pasted_and_a_dropped_image_go_out_with_the_prompt() {
    let mut d = data("idle");
    d.images.insert(SHOT.to_owned(), ImageAttachment { media_type: "image/png".to_owned(), base64: PNG.to_owned() });
    let backend = Arc::new(FakeBackend::from_data(d));
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(first_idle()));

    let pixels: Vec<u8> = (0..4 * 4).flat_map(|i| if i % 2 == 0 { [255, 255, 255, 255] } else { [0, 0, 0, 255] }).collect();
    let Some(image) = ClipboardImage::from_rgba(4, 4, &pixels) else { panic!("a 4×4 image") };
    rt.paste_content(ClipboardContent::default().with_image(image));
    rt.frame(0.0);
    attached(&mut rt, 1);
    assert_eq!(box_text(&rt), "", "the image did not paste as text");

    let [x, y, w, h] = rect(&rt, "composer-box");
    rt.drop_files(vec![PathBuf::from(SHOT)], Some((x + w / 2.0, y + h / 2.0)));
    attached(&mut rt, 2);
    settle(&mut rt);
    assert!(elements(&rt).has("attachment-0") && elements(&rt).has("attachment-1"), "a chip each");

    type_text(&mut rt, "What is on these?");
    enter(&mut rt);
    let sent = sent_images(&backend);
    let [(text, images)] = sent.as_slice() else { panic!("one prompt: {sent:?}") };
    assert_eq!(text, "What is on these?");
    let types: Vec<&str> = images.iter().map(|i| i.media_type.as_str()).collect();
    assert_eq!(types, ["image/png", "image/png"], "the paste, then the drop");
    assert_eq!(images[1].base64, PNG, "the dropped file's own bytes");
    assert!(rt.state.chat.attachments.is_empty(), "the chips went with it");
}

#[test]
fn an_image_alone_sends_with_an_empty_text() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(first_idle()));
    let Some(image) = ClipboardImage::from_rgba(2, 2, &[0; 16]) else { panic!("a 2×2 image") };
    rt.paste_content(ClipboardContent::default().with_image(image));
    rt.frame(0.0);
    attached(&mut rt, 1);
    enter(&mut rt);
    let sent = sent_images(&backend);
    assert!(matches!(sent.as_slice(), [(text, images)] if text.is_empty() && images.len() == 1), "{sent:?}");
}

#[test]
fn cmd_v_with_nothing_focused_attaches_a_clipboard_image() {
    let mut rt = runtime("idle");
    crate::transcript::open(&mut rt, first_idle());
    assert_eq!(rt.state.focus(), ccm_domain::machines::focus::escape::KeyFocus::Body);
    let pixels: Vec<u8> = (0..4 * 4).flat_map(|i| if i % 2 == 0 { [255, 255, 255, 255] } else { [0, 0, 0, 255] }).collect();
    let Some(image) = ClipboardImage::from_rgba(4, 4, &pixels) else { panic!("a 4×4 image") };
    clipboard(&mut rt).set_content(ClipboardContent::default().with_image(image));
    cmd(&mut rt, 'v');
    attached(&mut rt, 1);
    settle(&mut rt);
    assert_eq!(box_text(&rt), "", "the image did not paste as text");
    assert_eq!(focused(&rt).as_deref(), Some("composer"));
    assert!(elements(&rt).has("attachment-0"), "a chip over the box");
}
