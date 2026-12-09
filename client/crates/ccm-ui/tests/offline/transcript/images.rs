//! Screenshots in a transcript draw as readable thumbnails: each at its own aspect ratio, as large as its column and
//! the thumbnail's height cap allow, whatever the window's width. Over a generated session whose prompt carries a
//! 2000×405 window strip, a 474×140 crop, a tall portrait, a square, an icon and a 100×1000 sliver, and whose tool
//! result carries another wide strip, in Everything so the result shows; a press still opens the image whole in the
//! lightbox. And a reply naming PNG files on disk by a `file://` link and by a bare path in its prose draws each file's
//! thumbnail under it, which a press opens whole too.

use ccm_ui::State;
use ccm_ui::state::catalog::Picture;
use ccm_ui::tokens::transcript::{IMAGE_MIN, INLINE_THUMB_MAX_H, THUMB_MAX_H};
use rune::{ElementInfo, Runtime};

use super::open;
use crate::support::{NARROW, Seed, TestApp, press_labelled, rect, settle};
use crate::test_app::screenshots::{BARE_SHOT, LINK_SHOT, LINKS, NAME, PROMPT_SHOTS, RESULT_SHOT, with_image_links, with_screenshots};

/// The frame's border, on each side of the picture.
const BORDER: f32 = 1.0;

fn shots_open(size: (f32, f32)) -> TestApp {
    let mut app = with_screenshots(Seed::new().size(size)).start();
    open(&mut app, NAME);
    app.rt.update(|s, _| s.set_mode("everything"));
    app.rt.state.transcript_view().images.wait();
    settle(&mut app.rt);
    app
}

/// The live element at a path ending `end`.
fn at(rt: &Runtime<State>, end: &str) -> ElementInfo {
    let found = rt.elements().into_iter().find(|e| !e.exiting && e.path.ends_with(end));
    found.unwrap_or_else(|| panic!("nothing drawn at …{end}"))
}

/// Checks the thumbnail of a `px` image at `…/<strip>/image-<i>` against the room its strip's parent gives it: its
/// frame inside the room, its picture at the image's ratio and as large as the room and the height cap allow.
fn sized(rt: &Runtime<State>, strip: &str, i: usize, px: (u32, u32), at_size: (f32, f32)) {
    let frame = at(rt, &format!("/{strip}/image-{i}"));
    let [_, _, pw, ph] = at(rt, &format!("{}/#0", frame.path)).rect;
    let room_path = frame.path.rsplit_once('/').and_then(|(strip, _)| strip.rsplit_once('/')).map_or("", |(p, _)| p);
    let room = at(rt, room_path).rect;
    let [x, _, w, h] = frame.rect;
    let (iw, ih) = (px.0 as f32, px.1 as f32);
    let what = format!("{iw}×{ih} in {strip} at {at_size:?}: drawn {pw}×{ph} in a {w}×{h} frame in a {}-wide room", room[2]);
    assert!(x >= room[0] - 0.5 && x + w <= room[0] + room[2] + 0.5, "{what} overflows its room at x {x}");
    assert!(ph <= THUMB_MAX_H + 0.5, "{what} is taller than the thumbnail's cap");
    assert!(h <= (THUMB_MAX_H + 2.0 * BORDER).max(IMAGE_MIN) + 0.5, "{what}: its frame is taller than the cap");
    assert!(((pw / ph) - iw / ih).abs() / (iw / ih) < 0.01, "{what} is not at the image's ratio");
    // As large as allowed: never past the image's own size, and held back only by the cap or the room's width.
    let tallest = ih.min(THUMB_MAX_H);
    let full_h = (ph - tallest).abs() < 0.5;
    let full_w = (pw + 2.0 * BORDER - room[2]).abs() < 0.5;
    assert!(full_h || full_w, "{what}, smaller than its room and cap allow ({}×{tallest})", tallest * iw / ih);
}

#[test]
fn wide_tall_square_and_small_screenshots_draw_as_large_as_their_column_and_cap_allow() {
    for size in [ccm_ui::tokens::WINDOW, NARROW] {
        let mut app = shots_open(size);
        let rt = &mut app.rt;
        for (i, &px) in PROMPT_SHOTS.iter().enumerate() {
            sized(rt, "images", i, px, size);
        }
        sized(rt, "result-images", 0, RESULT_SHOT, size);
        press_labelled(rt, "Image 1, click to view");
        let [.., w, h] = rect(rt, "lightbox-image");
        assert!(w > 0.0 && ((w / h) - 2000.0 / 405.0).abs() < 0.05, "the lightbox shows the strip whole: {w}×{h}");
    }
}

/// Pumps until every image file the open transcript asked for came back, then lets their pictures decode and draw.
pub fn read_named(app: &mut TestApp) {
    app.pump_until("the named image files' reads", |rt| rt.state.data().pictures.values().all(|p| !matches!(p, Picture::Asked)));
    app.rt.state.transcript_view().images.wait();
    settle(&mut app.rt);
}

#[test]
fn image_files_a_reply_names_by_file_link_and_bare_path_draw_as_thumbnails_under_it() {
    let mut app = with_image_links(Seed::new()).start();
    open(&mut app, LINKS);
    read_named(&mut app);
    let rt = &mut app.rt;
    let read: Vec<&String> = rt.state.data().pictures.iter().filter(|(_, p)| matches!(p, Picture::Read(_))).map(|(path, _)| path).collect();
    let names: Vec<&str> = read.iter().filter_map(|p| p.rsplit_once('/')).map(|(_, name)| name).collect();
    assert_eq!(names, ["bare.png", "link shot.png"], "the link's href decoded without its fragment, and the bare path, read");
    let strip = at(rt, "/inline-images");
    let third = format!("{}/image-2", strip.path);
    assert!(!rt.elements().iter().any(|e| !e.exiting && e.path == third), "one thumbnail each for the linked file and the bare path");
    let reply = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with("Saved the narrow one")));
    let reply = reply.unwrap_or_else(|| panic!("the list item's text is drawn"));
    assert!(strip.rect[1] >= reply.rect[1] + reply.rect[3] - 0.5, "the thumbnails sit under the reply's prose");
    for (i, px) in [LINK_SHOT, BARE_SHOT].into_iter().enumerate() {
        let [_, _, pw, ph] = at(rt, &format!("/inline-images/image-{i}/#0")).rect;
        assert!(ph <= INLINE_THUMB_MAX_H + 0.5, "thumbnail {i} is capped at the inline height: {pw}×{ph}");
        let ratio = px.0 as f32 / px.1 as f32;
        assert!(((pw / ph) - ratio).abs() / ratio < 0.01, "thumbnail {i} keeps its file's ratio: {pw}×{ph}");
    }
    press_labelled(rt, "Image 1, click to view");
    let [.., w, h] = rect(rt, "lightbox-image");
    let ratio = LINK_SHOT.0 as f32 / LINK_SHOT.1 as f32;
    assert!(w > 0.0 && ((w / h) - ratio).abs() < 0.05, "the lightbox shows the linked file whole: {w}×{h}");
}
