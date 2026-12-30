//! Copy as image through the turn menu: a reply with open cards and its diffs drawn again in a runtime of its own,
//! put on the clipboard as a PNG the turn's size plus its padding at twice the scale, without the hover actions or the
//! `⚑` the window shows over it; a turn past the size limit reported as too tall, and a clipboard that refuses the
//! picture reported as a failed copy.

use ccm_domain::backend::transcript::TurnKind;
use ccm_ui::WindowShell;
use ccm_ui::state::capture::{Draw, Job};
use ccm_ui::state::transcript::RowKind;
use ccm_ui::tokens::transcript::{CAPTURE_PAD, CAPTURE_SCALE};
use ccm_ui::views::transcript::capture;
use rune::clipboard::MemoryClipboard;
use rune::{ClipboardImage, Runtime};

use super::opened;
use crate::support::{Seed, TestApp, click, elements, gpu_slot, rect, rect_in, right_click, settle};

/// `claude-edit-diff` in Everything, its first reply holding a diff in view, the clipboard in memory; the row's key.
fn diff_reply() -> (TestApp, MemoryClipboard, String) {
    diff_reply_drawn_by(on_a_slot)
}

/// Copy as image as the app draws it, holding a GPU slot.
fn on_a_slot(job: Job) -> Result<ClipboardImage, String> {
    let _slot = gpu_slot::take();
    capture::render(job)
}

/// `diff_reply` in a window whose copies `draw` draws.
fn diff_reply_drawn_by(draw: Draw) -> (TestApp, MemoryClipboard, String) {
    let mut app = opened(Seed::new().drawing(draw), "claude-edit-diff");
    let rt = &mut app.rt;
    let board = rune::clipboard::memory();
    rt.use_clipboard(&board);
    rt.update(|s, _| s.session_mut().set_mode("everything"));
    settle(rt);
    let tv = rt.state.session().transcript_view();
    let row = tv.rows().iter().find(|r| match &r.kind {
        RowKind::Turn(tr) => tr.cards.iter().any(|(_, c)| c.is_diff()) && matches!(tv.turns()[r.turn].kind, TurnKind::Assistant { .. }),
        _ => false,
    });
    let Some(key) = row.map(|r| r.key.clone()) else { panic!("no reply with a diff") };
    let at = key.clone();
    rt.update(move |_, tx| tx.scroll_key_to(at.clone(), ccm_ui::tokens::transcript::JUMP_TOP));
    settle(rt);
    (app, board, key)
}

/// Copies row `key` as an image from its right-click menu and waits for the copy to land.
fn copy(rt: &mut Runtime<WindowShell>, key: &str) {
    right_click(rt, key);
    click(rt, "turn-copy-image");
    landed(rt);
}

/// Frames until the copy's worker has drawn and a poll put its outcome up.
fn landed(rt: &mut Runtime<WindowShell>) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while rt.state.session().capturing() {
        assert!(std::time::Instant::now() < until, "the copy never finished");
        std::thread::yield_now();
        rt.frame(0.0);
    }
}

/// The clipboard's picture, decoded.
struct Pic {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Pic {
    fn at(&self, x: u32, y: u32) -> &[u8] {
        let i = ((y * self.width + x) * 4) as usize;
        &self.rgba[i..i + 4]
    }
}

/// The clipboard's picture, also written as snap `capture-<name>` for the visual pass (`support::snap_path`).
fn png(board: &MemoryClipboard, name: &str) -> Pic {
    let Some(image) = board.content().and_then(|c| c.image().cloned()) else { panic!("no image on the clipboard") };
    if let Some(path) = crate::support::snap_path(&format!("capture-{name}")) {
        let dir = path.parent().unwrap_or_else(|| panic!("{} has no folder", path.display()));
        std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, image.png())).unwrap_or_else(|e| panic!("{e}"));
    }
    let decoded = rune::image::png_rgba8(image.png()).unwrap_or_else(|e| panic!("not a PNG: {e}"));
    Pic { width: decoded.width(), height: decoded.height(), rgba: decoded.into_raw() }
}

/// The rect of turn `key` as the window draws it: its own root, inside the focus ring's room its body leaves either side.
fn drawn(rt: &Runtime<WindowShell>, key: &str) -> [f32; 4] {
    let root = format!("body:{key}/#0");
    let found = rt.elements().into_iter().find(|e| !e.exiting && e.path.ends_with(&root));
    found.map(|e| e.rect).unwrap_or_else(|| panic!("no {root:?}"))
}

#[test]
fn copy_as_image_puts_the_turn_on_the_clipboard_at_twice_its_size() {
    let (mut app, board, key) = diff_reply();
    let rt = &mut app.rt;
    copy(rt, &key);
    let body = drawn(rt, &key);
    let pic = png(&board, "diff-reply");
    let want = |pt: f32| ((pt + CAPTURE_PAD + CAPTURE_PAD) * CAPTURE_SCALE).ceil();
    assert_eq!(pic.width as f32, want(body[2]), "the turn's width and its padding, at twice the scale");
    assert!((pic.height as f32 - want(body[3])).abs() <= CAPTURE_SCALE * 2.0, "{} tall for a {}-point turn", pic.height, body[3]);
    assert_eq!(rt.state.session().captured(&key), Some(&Ok(())));
    assert!(elements(rt).texts_under(&key).contains(&"image copied ✓"));
}

#[test]
fn the_copy_leaves_out_the_hover_actions_and_the_flag() {
    let (mut app, board, key) = diff_reply();
    let rt = &mut app.rt;
    right_click(rt, &key);
    click(rt, "turn-bookmark");
    settle(rt);
    let [x, y, w, _] = rect_in(rt, &key, "head");
    rt.pointer_move(x + w / 2.0, y + 2.0);
    rt.frame(0.0);
    let body = drawn(rt, &key);
    let at = |r: [f32; 4]| [r[0] - body[0] + CAPTURE_PAD, r[1] - body[1] + CAPTURE_PAD, r[2], r[3]];
    let (actions, flag, time) = (at(rect_in(rt, &key, "actions")), at(rect_in(rt, &key, "bookmark-flag")), at(rect_in(rt, &key, "time")));
    let shown = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("actions") && e.path.contains(key.as_str()));
    assert_eq!(shown.map(|e| e.opacity), Some(1.0), "the window shows the actions over the turn");
    copy(rt, &key);
    let pic = png(&board, "bookmarked-hovered");
    let ground = pic.at(1, 1).to_vec();
    let inked = |[x, y, w, h]: [f32; 4]| {
        let px = |v: f32| (v * CAPTURE_SCALE) as u32;
        (px(x)..px(x + w)).flat_map(|i| (px(y)..px(y + h)).map(move |j| (i, j))).any(|(i, j)| pic.at(i, j) != ground.as_slice())
    };
    assert!(inked(time), "the time draws where the window draws it");
    assert!(!inked(actions), "no ⋯ row where the window shows it");
    assert!(!inked(flag), "no ⚑");
}

/// The most device pixels down `tight` lets a picture run.
const TIGHT_PX: f32 = 64.0;

/// Copy as image under a limit that a turn over twice `TIGHT_PX` points tall passes at half scale.
fn tight(job: Job) -> Result<ClipboardImage, String> {
    let _slot = gpu_slot::take();
    capture::render_within(job, TIGHT_PX)
}

#[test]
fn a_turn_too_tall_to_capture_says_so() {
    let (mut app, board, key) = diff_reply_drawn_by(tight);
    let rt = &mut app.rt;
    let [_, _, _, h] = rect(rt, &format!("body:{key}"));
    assert!(h > TIGHT_PX * 2.0, "the turn would draw at under half scale");
    copy(rt, &key);
    assert_eq!(rt.state.session().captured(&key), Some(&Err("Message too tall to capture".to_owned())));
    assert!(board.content().and_then(|c| c.image().cloned()).is_none(), "nothing copied");
    assert!(elements(rt).texts_under(&key).contains(&"copy failed"));
}

#[test]
fn a_clipboard_that_refuses_the_picture_says_the_copy_failed() {
    let (mut app, board, key) = diff_reply();
    let rt = &mut app.rt;
    board.fail_writes(Some("the pasteboard refused the write"));
    copy(rt, &key);
    assert_eq!(rt.state.session().captured(&key), Some(&Err("the pasteboard refused the write".to_owned())));
    assert!(elements(rt).texts_under(&key).contains(&"copy failed"));
}
