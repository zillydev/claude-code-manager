//! Screenshots in a transcript draw as readable thumbnails: each at its own aspect ratio, as large as its column and
//! the thumbnail's height cap allow, whatever the window's width. Over a generated session whose prompt carries a
//! 2000×405 window strip, a 474×140 crop, a tall portrait, a square, an icon and a 100×1000 sliver, and whose tool
//! result carries another wide strip, in Everything so the result shows; a press still opens the image whole in the
//! lightbox. And a reply whose list names PNG files on disk by a `file://` link and by a bare path draws each file's
//! thumbnail right under that list, above the paragraph after it (which names one again, drawn once), where a press
//! opens it whole too, find still paints each run's matches on their own words, and a reference link resolves; in a
//! reply that also holds a wide table and an Insight callout, the table scrolls and each thumbnail keeps to its block.
//! A reply naming those files relative to its session's folder draws them the same, and the example paths beside them
//! that no file is at stay plain text with no broken-image box. A prompt of images with no text, or only blank text,
//! draws no bubble: its first image sits under its head where a bubble would. A prompt's thumbnails, of any width and
//! one that could not be read, line up on its bubble's right edge; a tool result's line up on its box's left. A prompt's
//! thumbnail focused from the keyboard, flush with the row's right edge and its bottom, draws its whole focus ring, and
//! Tab or Shift-Tab onto one the viewport cuts brings it clear of the edge.

use ccm_ui::WindowShell;
use ccm_ui::state::catalog::TurnPicture;
use ccm_ui::tokens::transcript::{BOTTOM_FADE_H, FOCUS_RING_ROOM, IMAGE_MIN, INLINE_THUMB_MAX_H, THUMB_MAX_H};
use rune::{ElementInfo, Key, Mods, Runtime};

use super::find::{find, marks};
use super::{open, texts_under, viewport};
use crate::support::{NARROW, SCALE, Seed, TestApp, click, press, press_labelled, rect, reveal_turn, settle};
use crate::test_app::screenshots::{
    ASKED, BARE_SHOT, IMAGE_ONLY, IMAGE_ONLY_PROMPTS, LINK_SHOT, LINKS, LINKS_CLOSING, LINKS_ITEM, LINKS_MIXED, LINKS_MIXED_CLOSING,
    LINKS_SPEC, MOCKS, NAME, PROMPT_SHOTS, RELATIVE, RELATIVE_AGAIN, RELATIVE_MISSING, RELATIVE_REPLY, RESULT_SHOTS, STEERED,
    STEERED_PROMPTS, STEERED_WORDS, WORDED, uuid, with_image_links, with_image_only, with_question_images, with_relative_images,
    with_screenshots, with_steered_images,
};

/// The frame's border, on each side of the picture.
const BORDER: f32 = 1.0;

fn shots_open(size: (f32, f32)) -> TestApp {
    let mut app = with_screenshots(Seed::new().size(size)).start();
    open(&mut app, NAME);
    app.rt.update(|s, _| s.session_mut().set_mode("everything"));
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    app
}

/// The live element at a path ending `end`.
fn at(rt: &Runtime<WindowShell>, end: &str) -> ElementInfo {
    let found = rt.elements().into_iter().find(|e| !e.exiting && e.path.ends_with(end));
    found.unwrap_or_else(|| panic!("nothing drawn at …{end}"))
}

/// Checks the thumbnail of a `px` image at `…/<strip>/image-<i>` against the room its strip's parent gives it: its
/// frame inside the room, its picture at the image's ratio and as large as the room and the height cap allow.
fn sized(rt: &Runtime<WindowShell>, strip: &str, i: usize, px: (u32, u32), at_size: (f32, f32)) {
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
        for (i, &px) in RESULT_SHOTS.iter().enumerate() {
            sized(rt, "result-images", i, px, size);
        }
        press_labelled(rt, "Image 1, click to view");
        let [.., w, h] = rect(rt, "lightbox-image");
        assert!(w > 0.0 && ((w / h) - 2000.0 / 405.0).abs() < 0.05, "the lightbox shows the strip whole: {w}×{h}");
    }
}

/// The live element keyed `key` under the element keyed `scope`, if one is drawn.
fn under(rt: &Runtime<WindowShell>, scope: &str, key: &str) -> Option<ElementInfo> {
    let all = rt.elements();
    let outer = all.iter().find(|e| !e.exiting && e.key.as_deref() == Some(scope)).map(|e| format!("{}/", e.path))?;
    all.into_iter().find(|e| !e.exiting && e.path.starts_with(&outer) && e.key.as_deref() == Some(key))
}

fn rect_under(rt: &Runtime<WindowShell>, scope: &str, key: &str) -> Option<[f32; 4]> {
    under(rt, scope, key).map(|e| e.rect)
}

#[test]
fn an_image_only_prompt_draws_its_images_under_its_head_with_no_empty_bubble() {
    let mut app = with_image_only(Seed::new()).start();
    open(&mut app, IMAGE_ONLY);
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    let rt = &mut app.rt;
    let [alone, blank, worded] = IMAGE_ONLY_PROMPTS.map(|n| format!("turn:{}", uuid(n)));

    reveal_turn(rt, &worded);
    let row_ = |key: &str| rect_under(rt, &worded, key).unwrap_or_else(|| panic!("no {key:?} in the worded prompt"));
    let (head, bubble, image) = (row_("head"), row_("bubble"), row_("image-0"));
    assert_eq!(texts_under(rt, &worded).last().map(String::as_str), Some(WORDED), "words still draw in their bubble");
    assert!(image[1] > bubble[1] + bubble[3], "its image sits under its bubble: {image:?} under {bubble:?}");
    let under_head = bubble[1] - (head[1] + head[3]);

    for (row, what) in [(alone, "no text"), (blank, "blank text")] {
        reveal_turn(rt, &row);
        assert_eq!(rect_under(rt, &row, "bubble"), None, "a prompt with {what} draws no bubble");
        let head = rect_under(rt, &row, "head").unwrap_or_else(|| panic!("the {what} prompt has its head"));
        let Some(image) = rect_under(rt, &row, "image-0") else { panic!("the {what} prompt draws its images") };
        let gap = image[1] - (head[1] + head[3]);
        assert!((gap - under_head).abs() < 0.5, "the {what} prompt's first image sits {gap} under its head, as a bubble does {under_head}");
    }
}

/// A prompt sent while Claude worked is on file only as a `queued_command` attachment, which carries its images.
#[test]
fn a_steers_images_draw_under_its_words_or_alone() {
    let mut app = with_steered_images(Seed::new()).start();
    open(&mut app, STEERED);
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    let rt = &mut app.rt;
    let [worded, alone] = STEERED_PROMPTS.map(|n| format!("turn:{}", uuid(n)));

    reveal_turn(rt, &worded);
    assert_eq!(texts_under(rt, &worded).last().map(String::as_str), Some(STEERED_WORDS));
    let Some(bubble) = rect_under(rt, &worded, "bubble") else { panic!("the steer's words draw in a bubble") };
    let Some(image) = rect_under(rt, &worded, "image-0") else { panic!("the worded steer draws its image") };
    assert!(image[1] > bubble[1] + bubble[3], "its image sits under its bubble: {image:?} under {bubble:?}");

    reveal_turn(rt, &alone);
    assert!(rect_under(rt, &alone, "image-0").is_some(), "a steer of an image alone draws it");
    assert_eq!(rect_under(rt, &alone, "bubble"), None, "with no empty bubble");
}

/// Pumps until every image file the open transcript asked for came back, then lets their pictures decode and draw.
pub fn read_named(app: &mut TestApp) {
    app.pump_until("the named image files' reads", |rt| {
        rt.state.session().data().turn_pictures.values().flat_map(|m| m.values()).all(|p| !matches!(p, TurnPicture::Asked))
    });
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
}

/// The live text element starting `start`.
fn text_at(rt: &Runtime<WindowShell>, start: &str) -> ElementInfo {
    let found = rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with(start)));
    found.unwrap_or_else(|| panic!("no text starting {start:?} is drawn"))
}

/// The thumbnail strips drawn in the reply holding the text starting `start`, top to bottom.
fn reply_strips(rt: &Runtime<WindowShell>, start: &str) -> Vec<ElementInfo> {
    let text = text_at(rt, start);
    let reply = text.path.split_once("/blocks/").map_or(text.path.as_str(), |(reply, _)| reply).to_owned();
    let mut strips: Vec<ElementInfo> =
        rt.elements().into_iter().filter(|e| !e.exiting && e.path.starts_with(&reply) && e.path.ends_with("/inline-images")).collect();
    strips.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    strips
}

/// Wheels the transcript so the element at `path` sits near its top.
fn scroll_to(rt: &mut Runtime<WindowShell>, path: &str) {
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
    let read: Vec<&String> = rt
        .state
        .session()
        .data()
        .turn_pictures
        .values()
        .flatten()
        .filter(|(_, p)| matches!(p, TurnPicture::Read(_)))
        .map(|(k, _)| &k.path)
        .collect();
    let mut names: Vec<&str> = read.iter().filter_map(|p| p.rsplit_once('/')).map(|(_, name)| name).collect();
    names.sort_unstable();
    names.dedup();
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
        let frame = at(rt, &format!("{}/image-{i}", strip.path)).rect;
        assert!((frame[0] - strip.rect[0]).abs() < 0.5, "thumbnail {i} {frame:?} starts at its strip {:?}", strip.rect);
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
    let pictures = &rt.state.session().data().turn_pictures[&ccm_domain::MachineId::Local];
    let read = |file: &str| pictures.iter().find(|(k, _)| k.path.ends_with(&format!("/work/{file}"))).map(|(_, pic)| pic);
    for file in ["shots/bare.png", "shots/link shot.png"] {
        assert!(matches!(read(file), Some(TurnPicture::Read(_))), "{file} read in the session's folder: {:?}", pictures.keys());
    }
    for file in RELATIVE_MISSING {
        assert!(matches!(read(file), Some(TurnPicture::Missing(_))), "{file} looked for in the session's folder: {:?}", pictures.keys());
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

/// Once a reply's image is archived, overwriting or deleting the file keeps that turn's pinned snapshot viewable
/// with a subtle `snapshot`/`archived` note, while an unpinned missing path draws once created and clicking a deleted
/// local image link opens its archived snapshot in the lightbox.
#[test]
fn archived_snapshots_survive_overwrite_and_deletion_and_missing_files_draw_once_created() {
    use ccm_domain::backend::transcript::ImageSource;
    let mut app = with_relative_images(Seed::new()).start();
    open(&mut app, RELATIVE);
    read_named(&mut app);
    let local = ccm_domain::MachineId::Local;
    let path = |rt: &Runtime<WindowShell>, file: &str| {
        let pictures = &rt.state.session().data().turn_pictures[&local];
        let found = pictures.keys().find(|k| k.path.ends_with(&format!("/work/{file}"))).map(|k| k.path.clone());
        found.unwrap_or_else(|| panic!("{file} was never read: {:?}", pictures.keys()))
    };
    let (bare, next) = (path(&app.rt, "shots/bare.png"), path(&app.rt, RELATIVE_MISSING[0]));
    let wide = crate::test_app::screenshots::png(LINK_SHOT.0, LINK_SHOT.1, 5);
    std::fs::write(&bare, &wide).unwrap_or_else(|e| panic!("{bare}: {e}"));
    let made = std::path::Path::new(&next);
    std::fs::create_dir_all(made.parent().unwrap_or(made)).unwrap_or_else(|e| panic!("{next}: {e}"));
    std::fs::write(made, crate::test_app::screenshots::png(BARE_SHOT.0, BARE_SHOT.1, 2)).unwrap_or_else(|e| panic!("{next}: {e}"));

    open(&mut app, "inbox/dark");
    open(&mut app, RELATIVE);
    app.pump_until("reopen reports snapshot for overwritten bare.png and reads created file", |rt| {
        let pictures = &rt.state.session().data().turn_pictures[&local];
        let snap = pictures.iter().any(|(k, v)| k.path == bare && matches!(v, TurnPicture::Read(ti) if ti.source == ImageSource::Snapshot));
        let created = pictures.iter().any(|(k, v)| k.path == next && matches!(v, TurnPicture::Read(ti) if ti.source == ImageSource::Live));
        snap && created
    });
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    let rt = &mut app.rt;
    let strip = reply_strips(rt, RELATIVE_REPLY).swap_remove(0);
    scroll_to(rt, &strip.path);
    let strip = reply_strips(rt, RELATIVE_REPLY).swap_remove(0);
    let [_, _, pw, ph] = at(rt, &format!("{}/slot-0/image-0/#0", strip.path)).rect;
    let bare_ratio = BARE_SHOT.0 as f32 / BARE_SHOT.1 as f32;
    assert!(((pw / ph) - bare_ratio).abs() / bare_ratio < 0.01, "earlier reply keeps its pinned narrow ratio: {pw}×{ph}");
    assert!(
        rt.elements().iter().any(|e| !e.exiting && e.path.ends_with("/image-0-note")),
        "overwritten snapshot draws subtle snapshot note"
    );
    let third = format!("{}/image-2", strip.path);
    assert!(rt.elements().iter().any(|e| !e.exiting && e.path == third), "the created file draws a thumbnail too");

    // Delete bare.png completely and reopen: still viewable as Archived, and clicking its link opens the lightbox.
    std::fs::remove_file(&bare).unwrap_or_else(|e| panic!("{bare}: {e}"));
    open(&mut app, "inbox/dark");
    open(&mut app, RELATIVE);
    app.pump_until("reopen reports archived for deleted bare.png", |rt| {
        let pictures = &rt.state.session().data().turn_pictures[&local];
        pictures.iter().any(|(k, v)| k.path == bare && matches!(v, TurnPicture::Read(ti) if ti.source == ImageSource::Archived))
    });
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    app.rt.update(|s, tx| s.session_mut().open_link("shots/bare.png", tx));
    settle(&mut app.rt);
    assert!(
        app.rt.elements().iter().any(|e| !e.exiting && e.path.ends_with("/lightbox-scrim")),
        "clicking a deleted local image link opens its archived snapshot in the lightbox"
    );
    assert!(
        app.rt.elements().iter().any(|e| !e.exiting && e.path.ends_with("/lightbox-source") && e.text.as_deref() == Some("archived")),
        "lightbox pill shows subtle archived label"
    );
}

fn right(r: [f32; 4]) -> f32 {
    r[0] + r[2]
}

#[test]
fn a_prompts_thumbnails_line_up_on_its_right_edge_and_a_results_on_its_left() {
    for size in [ccm_ui::tokens::WINDOW, NARROW] {
        let app = shots_open(size);
        let rt = &app.rt;
        let strip = at(rt, "/side/images");
        let bubble = at(rt, &strip.path.replace("/side/images", "/side/bubble")).rect;
        let frames: Vec<[f32; 4]> = (0..PROMPT_SHOTS.len()).map(|i| at(rt, &format!("/side/images/image-{i}")).rect).collect();
        assert!(frames.iter().any(|f| f[2] + 0.5 < bubble[2]), "at {size:?} some thumbnail is narrower than the bubble: {frames:?}");
        for (i, f) in frames.iter().enumerate() {
            assert!(
                (right(*f) - right(bubble)).abs() < 0.5,
                "at {size:?} prompt thumbnail {i} {f:?} ends where the bubble {bubble:?} does"
            );
        }
        let result = at(rt, "/result-images").rect;
        let shots: Vec<[f32; 4]> = (0..RESULT_SHOTS.len()).map(|i| at(rt, &format!("/result-images/image-{i}")).rect).collect();
        assert!(
            shots[1][2] + 0.5 < result[2],
            "at {size:?} the result's second thumbnail {:?} is narrower than its strip {result:?}",
            shots[1]
        );
        for (i, shot) in shots.iter().enumerate() {
            assert!((shot[0] - result[0]).abs() < 0.5, "at {size:?} result thumbnail {i} {shot:?} starts at its strip {result:?}");
        }
    }

    let mut app = with_image_only(Seed::new()).start();
    open(&mut app, IMAGE_ONLY);
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    let rt = &mut app.rt;
    let [alone, _, worded] = IMAGE_ONLY_PROMPTS.map(|n| format!("turn:{}", uuid(n)));
    reveal_turn(rt, &alone);
    let head = rect_under(rt, &alone, "head").unwrap_or_else(|| panic!("the image-only prompt has its head"));
    for key in ["image-0", "image-1"] {
        let f = rect_under(rt, &alone, key).unwrap_or_else(|| panic!("the image-only prompt draws {key}"));
        assert!((right(f) - right(head)).abs() < 0.5, "the image-only prompt's {key} {f:?} ends where its head {head:?} does");
    }
    reveal_turn(rt, &worded);
    let bubble = rect_under(rt, &worded, "bubble").unwrap_or_else(|| panic!("the worded prompt has its bubble"));
    let tile = under(rt, &worded, "image-1").unwrap_or_else(|| panic!("the worded prompt draws its second image"));
    assert_eq!(tile.label.as_deref(), Some("An image that could not be read"), "the worded prompt's second image cannot be decoded");
    assert!((right(tile.rect) - right(bubble)).abs() < 0.5, "the missing-image tile {:?} ends where the bubble {bubble:?} does", tile.rect);
}

/// The painted outer ring round the frame at `frame` (points), with the clip it draws under, both in device pixels.
fn focus_ring(rt: &Runtime<WindowShell>, frame: [f32; 4]) -> Option<([f32; 4], [f32; 4])> {
    let [x, y, w, h] = frame.map(|v| v * SCALE);
    let rings = rt.instances().iter().filter(|i| i.fill == [0.0; 4] && i.border[3] > 0.0 && i.params[0] > 0.0);
    let round = rings.filter(|i| {
        let [rx, ry, rw, rh] = i.rect;
        rx < x && ry < y && rx + rw > x + w && ry + rh > y + h && (x - rx - i.params[0]).abs() < 1.0
    });
    round.map(|i| (i.rect, i.clip)).next()
}

#[test]
fn tab_brings_a_thumbnail_cut_by_the_viewport_clear_of_its_edges_and_fade() {
    let [alone, ..] = IMAGE_ONLY_PROMPTS;
    // Short enough that the first turn's second thumbnail runs past the bottom edge with the transcript at its top.
    let mut app = with_image_only(Seed::new().size((NARROW.0, 480.0))).start();
    open(&mut app, IMAGE_ONLY);
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    let rt = &mut app.rt;
    let turn = format!("turn:{}", uuid(alone));
    let [first, second] = [0, 1].map(|i| format!("/images/image-{i}"));
    let frame = |rt: &Runtime<WindowShell>, end: &str| {
        let found = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains(&turn) && e.path.ends_with(end));
        found.unwrap_or_else(|| panic!("{turn} draws no {end}"))
    };
    // Each way: the thumbnail focused before, the one a press then reaches, and the edge that cuts it by 10 points.
    for (from, to, mods, below) in
        [(&first, &second, Mods::default(), true), (&second, &first, Mods { shift: true, ..Mods::default() }, false)]
    {
        reveal_turn(rt, &turn);
        let key = turn.clone();
        rt.update(move |_, tx| tx.focus(key, true));
        settle(rt);
        if !below {
            press(rt, Key::Tab, Mods::default());
            settle(rt);
        }
        assert!(frame(rt, from).focused, "{from} has the focus first");
        let [x, top, w, h] = viewport(rt);
        let [_, y, _, fh] = frame(rt, to).rect;
        assert!(h >= fh + 2.0 * BOTTOM_FADE_H, "a {h}-tall viewport has room for {to} and the whole margin");
        rt.pointer_move(x + w / 2.0, top + h / 2.0);
        rt.wheel(x + w / 2.0, top + h / 2.0, if below { top + h + 10.0 - (y + fh) } else { top - 10.0 - y });
        settle(rt);
        let [_, y, _, fh] = frame(rt, to).rect;
        assert!(if below { y + fh > top + h } else { y < top }, "{to} is cut before the press: {y} + {fh} in {top} + {h}");
        press(rt, Key::Tab, mods);
        settle(rt);
        let shown = frame(rt, to);
        assert!(shown.focused, "the press reaches {to}");
        let [_, y, _, fh] = shown.rect;
        assert!(y >= top + FOCUS_RING_ROOM, "{to} at {y} leaves its ring room under the top edge {top}");
        assert!(y + fh <= top + h - BOTTOM_FADE_H + 0.5, "{to} ending at {} clears the fade above {}", y + fh, top + h);
    }
}

#[test]
fn a_keyboard_focused_prompt_thumbnail_draws_its_whole_focus_ring() {
    let [alone, blank, worded] = IMAGE_ONLY_PROMPTS;
    // Two of different widths, one alone and the widest, one under a bubble: each flush with the row's right edge.
    let thumbs = [(alone, 0), (alone, 1), (blank, 0), (worded, 0)];
    for size in [ccm_ui::tokens::WINDOW, NARROW] {
        let mut app = with_image_only(Seed::new().size(size)).start();
        open(&mut app, IMAGE_ONLY);
        app.rt.state.session().transcript_view().images.wait();
        settle(&mut app.rt);
        let rt = &mut app.rt;
        for (n, i) in thumbs {
            let turn = format!("turn:{}", uuid(n));
            reveal_turn(rt, &turn);
            let first = turn.clone();
            rt.update(move |_, tx| tx.focus(first, true));
            settle(rt);
            for _ in 0..i {
                press(rt, Key::Tab, Mods::default());
                settle(rt);
            }
            let what = format!("at {size:?} prompt {n}'s image-{i}");
            let focused = |rt: &Runtime<WindowShell>| rt.elements().into_iter().find(|e| e.focused && !e.exiting);
            let frame = focused(rt).filter(|e| e.path.contains(&turn) && e.path.ends_with(&format!("/images/image-{i}")));
            let Some(frame) = frame else { panic!("{what} takes the keyboard's focus") };
            // Clear of the scroll's own edges, which rightly cut what lies past them.
            scroll_to(rt, &frame.path);
            let Some(frame) = focused(rt).filter(|e| e.path == frame.path) else { panic!("{what} keeps focus as it scrolls") };
            let row = rect_under(rt, &turn, "head").unwrap_or_else(|| panic!("{what}: no head"));
            assert!((right(frame.rect) - right(row)).abs() < 0.5, "{what} {:?} is flush with its row's right edge {row:?}", frame.rect);
            let Some(([rx, ry, rw, rh], [x0, y0, x1, y1])) = focus_ring(rt, frame.rect) else { panic!("{what} draws no focus ring") };
            assert!(
                rx >= x0 - 0.5 && ry >= y0 - 0.5 && rx + rw <= x1 + 0.5 && ry + rh <= y1 + 0.5,
                "{what}'s focus ring {:?} is cut by its clip {:?}",
                [rx, ry, rw, rh],
                [x0, y0, x1, y1]
            );
        }
    }
}

#[test]
fn an_answered_question_keeps_the_images_it_named_after_their_files_are_gone() {
    let mut app = with_question_images(Seed::new(), "inbox/dark").start();
    open(&mut app, ASKED);
    read_named(&mut app);
    let drawn = |rt: &Runtime<WindowShell>| -> Vec<(u32, u32)> {
        let all = rt.elements();
        let pictures = all.iter().filter(|e| !e.exiting && e.path.contains("/question-images/") && e.path.ends_with("/#0"));
        pictures.filter(|e| !e.path.contains("-note/")).map(|e| (e.rect[2].round() as u32, e.rect[3].round() as u32)).collect()
    };
    let cap = INLINE_THUMB_MAX_H;
    let want: Vec<(u32, u32)> = MOCKS.iter().map(|(_, (w, h))| ((cap * *w as f32 / *h as f32).round() as u32, cap as u32)).collect();
    assert_eq!(drawn(&app.rt), want, "the question's and its option's mockups, small, and none for a path no file is at");

    let folder = app.rt.state.session().data().row(&app.sid(ASKED)).and_then(|r| r.cwd.clone()).unwrap_or_default();
    for (name, _) in MOCKS {
        std::fs::remove_file(std::path::Path::new(&folder).join(name)).unwrap_or_else(|e| panic!("{folder}/{name}: {e}"));
    }
    open(&mut app, "inbox/login");
    open(&mut app, ASKED);
    app.pump_until("both read from the archive", |rt| {
        use ccm_domain::backend::transcript::ImageSource;
        let read = rt.state.session().data().turn_pictures.values().flat_map(|m| m.values());
        read.filter(|p| matches!(p, TurnPicture::Read(i) if i.source == ImageSource::Archived)).count() == 2
    });
    read_named(&mut app);
    assert_eq!(drawn(&app.rt), want, "the saved copies draw as the files did");
}
