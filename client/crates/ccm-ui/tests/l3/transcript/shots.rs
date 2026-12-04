//! The image files a reply names (`cards`' "Show me the screenshots."): a Markdown image of a file the backend reads
//! draws its picture with its alt text and path under it, opening in the lightbox; one the backend cannot read says so
//! by its path; an image path in the prose's inline code draws a thumbnail under the reply when it reads, and nothing
//! when it does not; each path is read once; and a path's copy button puts it on the clipboard.

use std::sync::Arc;

use ccm_core::{Command, FakeBackend};
use ccm_domain::backend::transcript::TurnKind;
use ccm_ui::State;
use ccm_ui::state::Surface;
use ccm_ui::tokens::WINDOW;
use ccm_ui::tokens::transcript::JUMP_TOP;
use rune::Runtime;

use super::{opened, texts_under};
use crate::session_rows::ns;
use crate::support::{data, sent, settle};

/// `cards`' Claude session at the reply naming its screenshots, every read answered and decoded; the reply's key.
fn screenshots() -> (Arc<FakeBackend>, Runtime<State>, String) {
    let (backend, mut rt) = opened(data("cards"), &ns(0xe01), WINDOW);
    let tv = rt.state.transcript_view();
    let asks = |turn: usize| matches!(&tv.turns()[turn].kind, TurnKind::User { text, .. } if text == "Show me the screenshots.");
    let Some(at) = tv.rows().iter().position(|r| asks(r.turn)) else { panic!("no screenshots prompt") };
    let Some(key) = tv.rows().get(at + 1).map(|r| r.key.clone()) else { panic!("no reply") };
    let to = key.clone();
    rt.update(move |_, tx| tx.scroll_key_to(to.clone(), JUMP_TOP));
    settle(&mut rt);
    rt.state.transcript_view().images.wait();
    settle(&mut rt);
    settle(&mut rt);
    (backend, rt, key)
}

#[test]
fn a_replys_images_draw_with_their_paths_and_its_code_paths_as_thumbnails_each_read_once() {
    let (backend, rt, key) = screenshots();
    let under: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(key.as_str())).collect();
    let shown = under.iter().find(|e| e.label.as_deref() == Some("The settings page, click to view"));
    assert!(shown.is_some_and(|e| e.rect[2] > 0.0 && e.rect[3] > 0.0), "the read image draws its picture");
    let says = texts_under(&rt, &key);
    for text in ["The settings page ·", "/fake/shots/after.png", "image not found ·", "/fake/shots/gone.png"] {
        assert!(says.iter().any(|t| t == text), "{text:?} not drawn: {says:?}");
    }
    let thumbs: Vec<&str> = under.iter().filter(|e| e.path.contains("/code-images/")).filter_map(|e| e.key.as_deref()).collect();
    assert_eq!(thumbs.iter().filter(|k| k.starts_with("image-")).count(), 1, "before.png's thumbnail alone: {thumbs:?}");
    let mut asked = sent(&backend, |c| match c {
        Command::ReadImage { path } => Some(path),
        _ => None,
    });
    asked.sort();
    assert_eq!(asked, ["/fake/shots/after.png", "/fake/shots/before.png", "/fake/shots/gone.png", "~/shots/crash.png"]);
}

#[test]
fn a_shown_image_opens_in_the_lightbox_and_its_path_copies() {
    let (_backend, mut rt, key) = screenshots();
    let board = rune::clipboard::memory();
    rt.use_clipboard(&board);
    press_first(&mut rt, &key, "copy-path");
    assert_eq!(board.text().as_deref().map(String::as_str), Some("/fake/shots/after.png"), "the first image's path");
    press_first(&mut rt, &key, "image");
    settle(&mut rt);
    assert!(rt.state.overlays.layers().iter().any(|l| matches!(l.surface, Surface::Lightbox(_))));
}

/// Presses the first element keyed `child` in row `row`.
fn press_first(rt: &mut Runtime<State>, row: &str, child: &str) {
    let found = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains(row) && e.key.as_deref() == Some(child));
    let Some([x, y, w, h]) = found.map(|e| e.rect) else { panic!("no {child} in {row}") };
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(rt.double_click_interval + 0.01);
}
