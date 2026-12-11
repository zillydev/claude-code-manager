//! Screenshots in a transcript draw as readable thumbnails: each at its own aspect ratio, as large as its column and
//! the thumbnail's height cap allow, whatever the window's width. Over a generated session whose prompt carries a
//! 2000×405 window strip, a 474×140 crop, a tall portrait, a square, an icon and a 100×1000 sliver, and whose tool
//! result carries another wide strip, in Everything so the result shows; a press still opens the image whole in the
//! lightbox. And a reply whose list names PNG files on disk by a `file://` link and by a bare path draws each file's
//! thumbnail right under that list, above the paragraph after it (which names one again, drawn once), where a press
//! opens it whole too, find still paints each run's matches on their own words, and a reference link resolves; in a
//! reply that also holds a wide table and an Insight callout, the table scrolls and each thumbnail keeps to its block.
//! A reply naming those files relative to its session's folder draws them the same, and the example paths beside them
//! that no file is at stay plain text with no broken-image box.

use ccm_ui::State;
use ccm_ui::state::catalog::Picture;
use ccm_ui::tokens::transcript::{IMAGE_MIN, INLINE_THUMB_MAX_H, THUMB_MAX_H};
use rune::{ElementInfo, Runtime};

use super::find::{find, marks};
use super::open;
use crate::support::{NARROW, Seed, TestApp, click, press_labelled, rect, settle};
use crate::test_app::screenshots::{
    BARE_SHOT, LINK_SHOT, LINKS, LINKS_CLOSING, LINKS_ITEM, LINKS_MIXED, LINKS_MIXED_CLOSING, LINKS_SPEC, NAME, PROMPT_SHOTS, RELATIVE,
    RELATIVE_AGAIN, RELATIVE_MISSING, RELATIVE_REPLY, RESULT_SHOT, with_image_links, with_relative_images, with_screenshots,
};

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

/// The live text element starting `start`.
fn text_at(rt: &Runtime<State>, start: &str) -> ElementInfo {
    let found = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with(start)));
    found.unwrap_or_else(|| panic!("no text starting {start:?} is drawn"))
}

/// The thumbnail strips drawn in the reply holding the text starting `start`, top to bottom.
fn reply_strips(rt: &Runtime<State>, start: &str) -> Vec<ElementInfo> {
    let text = text_at(rt, start);
    let reply = text.path.split_once("/blocks/").map_or(text.path.as_str(), |(reply, _)| reply).to_owned();
    let mut strips: Vec<ElementInfo> =
        rt.elements().into_iter().filter(|e| !e.exiting && e.path.starts_with(&reply) && e.path.ends_with("/inline-images")).collect();
    strips.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    strips
}

/// Wheels the transcript so the element at `path` sits near its top.
fn scroll_to(rt: &mut Runtime<State>, path: &str) {
    let [x, top, w, h] = rect(rt, "transcript-scroll");
    let y = at(rt, path).rect[1];
    rt.pointer_move(x + w / 2.0, top + h / 2.0);
    rt.wheel(x + w / 2.0, top + h / 2.0, top + INLINE_THUMB_MAX_H - y);
    settle(rt);
}

#[test]
fn image_files_a_reply_lists_draw_as_thumbnails_under_the_list_above_the_next_paragraph() {
    let mut app = with_image_links(Seed::new()).start();
    open(&mut app, LINKS);
    read_named(&mut app);
    let rt = &mut app.rt;
    let read: Vec<&String> = rt.state.data().pictures.iter().filter(|(_, p)| matches!(p, Picture::Read(_))).map(|(path, _)| path).collect();
    let names: Vec<&str> = read.iter().filter_map(|p| p.rsplit_once('/')).map(|(_, name)| name).collect();
    assert_eq!(names, ["bare.png", "link shot.png"], "the link's href decoded without its fragment, and the bare path, read");
    let strips = reply_strips(rt, LINKS_ITEM);
    assert_eq!(strips.len(), 1, "the closing paragraph names the bare file again, which draws once: {strips:?}");
    scroll_to(rt, &strips[0].path);
    let strip = &reply_strips(rt, LINKS_ITEM)[0];
    let third = format!("{}/image-2", strip.path);
    assert!(!rt.elements().iter().any(|e| !e.exiting && e.path == third), "one thumbnail each for the linked file and the bare path");
    let item = text_at(rt, LINKS_ITEM).rect;
    let closing = text_at(rt, LINKS_CLOSING).rect;
    let [_, y, _, h] = strip.rect;
    assert!(y >= item[1] + item[3] - 0.5, "the thumbnails sit under the list: strip at {y}, the last item ends {}", item[1] + item[3]);
    assert!(y + h <= closing[1] + 0.5, "the thumbnails sit above the closing paragraph: strip ends {}, it starts {}", y + h, closing[1]);
    for (i, px) in [LINK_SHOT, BARE_SHOT].into_iter().enumerate() {
        let [_, _, pw, ph] = at(rt, &format!("{}/image-{i}/#0", strip.path)).rect;
        assert!(ph <= INLINE_THUMB_MAX_H + 0.5, "thumbnail {i} is capped at the inline height: {pw}×{ph}");
        let ratio = px.0 as f32 / px.1 as f32;
        assert!(((pw / ph) - ratio).abs() / ratio < 0.01, "thumbnail {i} keeps its file's ratio: {pw}×{ph}");
    }
    press_labelled(rt, "Image 1, click to view");
    let [.., w, h] = rect(rt, "lightbox-image");
    let ratio = LINK_SHOT.0 as f32 / LINK_SHOT.1 as f32;
    assert!(w > 0.0 && ((w / h) - ratio).abs() < 0.05, "the lightbox shows the linked file whole: {w}×{h}");
}

/// A reply holding a wide table, an Insight callout naming the bare file and a closing paragraph naming the linked one:
/// the table still scrolls on its own, and each thumbnail draws under its own block, the callout's inside it.
#[test]
fn thumbnails_draw_under_their_blocks_beside_a_split_out_wide_table_and_inside_an_insight_callout() {
    let mut app = with_image_links(Seed::new()).start();
    open(&mut app, LINKS);
    read_named(&mut app);
    let rt = &mut app.rt;
    let table = text_at(rt, LINKS_MIXED).path.split_once("/blocks/").map(|(reply, _)| format!("{reply}/blocks/"));
    let table = table.unwrap_or_default();
    assert!(
        rt.elements().iter().any(|e| !e.exiting && e.path.starts_with(&table) && e.path.ends_with("/table-scroll")),
        "the table scrolls"
    );
    let strips = reply_strips(rt, LINKS_MIXED);
    assert_eq!(strips.len(), 2, "one strip in the callout, one under the closing paragraph: {strips:?}");
    assert!(strips[0].path.contains("/insight-body/"), "the bare file's thumbnail sits in the callout: {}", strips[0].path);
    let closing = text_at(rt, LINKS_MIXED_CLOSING).rect;
    assert!(strips[0].rect[1] + strips[0].rect[3] <= closing[1] + 0.5, "the callout's thumbnail sits above the closing paragraph");
    assert!(strips[1].rect[1] >= closing[1] + closing[3] - 0.5, "the linked file's thumbnail sits under the closing paragraph");
    let labels: Vec<Option<String>> = strips.iter().map(|s| at(rt, &format!("{}/image-0", s.path)).label).collect();
    let numbered = [Some("Image 1, click to view".to_owned()), Some("Image 2, click to view".to_owned())];
    assert_eq!(labels, numbered, "the reply's thumbnails are numbered in the order drawn");
}

#[test]
fn the_runs_thumbnails_split_a_reply_into_keep_find_marks_and_reference_links() {
    let mut app = with_image_links(Seed::new()).start();
    open(&mut app, LINKS);
    read_named(&mut app);
    let rt = &mut app.rt;
    click(rt, LINKS_SPEC);
    assert_eq!(rt.take_url_requests(), [LINKS_SPEC], "the closing run carries the reply's reference definitions");
    find(rt, "toolbar pinned");
    let painted = marks(rt);
    assert!(
        painted.iter().any(|(path, words)| path.contains("/run-1/") && words == "toolbar pinned"),
        "the closing paragraph's run paints its match at its own bytes: {painted:?}"
    );
}

/// The files a reply names by inline code (`shots/bare.png`) and by a `./` link, read in its session's folder, draw as
/// thumbnails under the paragraph naming them, once each though the next paragraph names one as `./shots/bare.png`;
/// the example paths it names that no file is at are looked for, found missing, and draw as text alone.
#[test]
fn relative_image_paths_draw_their_files_and_example_paths_stay_text() {
    let mut app = with_relative_images(Seed::new()).start();
    open(&mut app, RELATIVE);
    read_named(&mut app);
    let rt = &mut app.rt;
    let pictures = &rt.state.data().pictures;
    let read = |file: &str| pictures.iter().find(|(p, _)| p.ends_with(&format!("/work/{file}"))).map(|(_, pic)| pic);
    for file in ["shots/bare.png", "shots/link shot.png"] {
        assert!(matches!(read(file), Some(Picture::Read(_))), "{file} read in the session's folder: {:?}", pictures.keys());
    }
    for file in RELATIVE_MISSING {
        assert!(matches!(read(file), Some(Picture::Missing(_))), "{file} looked for in the session's folder: {:?}", pictures.keys());
    }
    let strips = reply_strips(rt, RELATIVE_REPLY);
    assert_eq!(strips.len(), 1, "one strip, under the paragraph that first names the files: {strips:?}");
    scroll_to(rt, &strips[0].path);
    let strip = &reply_strips(rt, RELATIVE_REPLY)[0];
    let third = format!("{}/image-2", strip.path);
    assert!(!rt.elements().iter().any(|e| !e.exiting && e.path == third), "`./shots/bare.png` draws no second thumbnail");
    let (reply, again) = (text_at(rt, RELATIVE_REPLY).rect, text_at(rt, RELATIVE_AGAIN).rect);
    let [_, y, _, h] = strip.rect;
    assert!(y >= reply[1] + reply[3] - 0.5 && y + h <= again[1] + 0.5, "the strip sits between the two paragraphs");
    for (i, px) in [BARE_SHOT, LINK_SHOT].into_iter().enumerate() {
        let [_, _, pw, ph] = at(rt, &format!("{}/image-{i}/#0", strip.path)).rect;
        let ratio = px.0 as f32 / px.1 as f32;
        assert!(ph <= INLINE_THUMB_MAX_H + 0.5 && ((pw / ph) - ratio).abs() / ratio < 0.01, "thumbnail {i}: {pw}×{ph}");
    }
    let live: Vec<ElementInfo> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
    let broken = live.iter().find(|e| e.path.ends_with("/path-chip") || e.text.as_deref().is_some_and(|t| t.contains("not found")));
    assert!(broken.is_none(), "an example path draws no broken-image box: {broken:?}");
    for words in [RELATIVE_MISSING[0], "the dark one"] {
        assert!(live.iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains(words))), "the code and the link's label stay: {words}");
    }
}
