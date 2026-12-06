//! A transcript's Rune facts: Markdown replies leaving their own selection group so one drag crosses rows, the
//! bottom report, and a card drawn offscreen at its own height for Copy as image.
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
use rune::{ClipboardImage, Cx, El, Env, Runtime, ScrollSpec, col, text};
use rune_kit::{Markdown, MarkdownStyle};

use crate::support::gpu_slot;

#[derive(Default)]
pub struct Chat {
    pub replies: Vec<String>,
    /// Rune's bottom reports, as they came.
    pub bottoms: Vec<bool>,
    /// Whether Markdown leaves its own selection group (`false` shows the default).
    pub joined: bool,
}

/// Each reply as Markdown in the scroll's one selection group. `selectable(true)` makes each document a group of
/// its own, so a drag would stop at the end of its reply: `selection_group(false)` on what `render` returns joins it.
pub fn reply(src: &str, dark: bool, joined: bool) -> El {
    let md = Markdown::new(src).selectable(true).render(&MarkdownStyle::neutral(dark));
    if joined { md.selection_group(false) } else { md }
}

pub fn chat(s: &Chat, cx: &mut Cx<Chat>) -> El {
    let rows = col().key("rows").w_full().selection_group(true).children(
        s.replies.iter().enumerate().map(|(i, r)| col().key(format!("r{i}")).w_full().child(reply(r, cx.system_dark(), s.joined))),
    );
    col()
        .key("scroll")
        .w_full()
        .h_full()
        .scroll(ScrollSpec::stick_bottom())
        // Reported once after the first layout, then only on a change, and kept by the element across view runs.
        .on_at_bottom_if(|s: &mut Chat, at| {
            s.bottoms.push(at);
            false
        })
        .child(rows)
}

/// What a picture shows: a snapshot of the row, built by the same builders the window uses.
pub struct Snapshot(pub String);

/// The card a picture is cut to: the view's root fills the runtime, so `Runtime::content_height` is the viewport's
/// height, and only the keyed card's rect says how tall the picture is.
pub fn shot(s: &Snapshot, _: &mut Cx<Snapshot>) -> El {
    col().w_full().h_full().child(col().key("card").w_full().padding(16.0).child(text(s.0.as_str())))
}

/// `src` drawn offscreen `width` wide at `scale`, as a PNG for the clipboard. A worker thread can run it: the
/// runtime and the GPU device are its own.
pub fn picture(src: &str, width: f32, scale: f32) -> Result<ClipboardImage, String> {
    let mut rt = Runtime::new(Snapshot(src.to_owned()), shot, (width, 100.0), Env::new(true, scale));
    rt.frame(0.0);
    let Some(h) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("card")).map(|e| e.rect[3]) else {
        return Err("no card".into());
    };
    rt.set_viewport((width, h), scale);
    rt.settle_all();
    rt.frame(0.0);
    let _slot = gpu_slot::take();
    let gpu = Gpu::try_new(Gpu::instance(), None)?;
    let (w, h) = ((width * scale) as u32, (h * scale).ceil() as u32);
    let target = Offscreen::new(&gpu.device, w, h);
    Renderer::new(&gpu.device, OFFSCREEN_FORMAT).render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
    ClipboardImage::from_rgba(w, h, &target.read(&gpu.device)).ok_or_else(|| "too big for the clipboard".into())
}

mod tests {
    use rune::{Env, Key, KeyEvent, Mods, Runtime, clipboard};

    use super::{Chat, Snapshot, chat, picture, shot};

    fn copied(joined: bool) -> String {
        let replies = vec!["Alpha opens.".to_owned(), "Omega closes.".to_owned()];
        let mut rt = Runtime::new(Chat { replies, joined, ..Chat::default() }, chat, (600.0, 400.0), Env::new(true, 2.0));
        rt.frame(0.0);
        let rect = |says: &str| {
            let found = rt.elements().into_iter().find(|e| e.text.as_deref() == Some(says)).map(|e| e.rect);
            found.unwrap_or_else(|| panic!("nothing says {says:?}"))
        };
        let ([x0, y0, _, h0], [x1, y1, w1, h1]) = (rect("Alpha opens."), rect("Omega closes."));
        let board = clipboard::memory();
        rt.use_clipboard(&board);
        rt.pointer_move(x0 + 1.0, y0 + h0 / 2.0);
        rt.pointer_down(x0 + 1.0, y0 + h0 / 2.0);
        rt.frame(0.0);
        rt.pointer_move(x1 + w1 - 1.0, y1 + h1 / 2.0);
        rt.frame(0.0);
        rt.pointer_up(x1 + w1 - 1.0, y1 + h1 / 2.0);
        rt.frame(0.0);
        rt.key(KeyEvent { key: Key::Command('c'), mods: Mods { cmd: true, ..Mods::default() } });
        rt.frame(0.0);
        board.text().map(|t| t.to_string()).unwrap_or_default()
    }

    #[test]
    fn a_drag_crosses_markdown_replies_only_once_each_leaves_its_own_selection_group() {
        assert_eq!(copied(false), "Alpha opens.", "each selectable document is a group of its own");
        assert_eq!(copied(true), "Alpha opens.\n\nOmega closes.");
    }

    #[test]
    fn the_bottom_is_reported_once_then_only_on_a_change_across_view_runs() {
        let replies = (0..40).map(|i| format!("Reply {i}.")).collect();
        let mut rt = Runtime::new(Chat { replies, ..Chat::default() }, chat, (600.0, 400.0), Env::new(true, 2.0));
        rt.frame(0.0);
        rt.frame(0.0);
        assert_eq!(rt.state.bottoms, [true], "a stick_bottom list opens at its end");
        rt.update(|s, _| s.replies.push("One more.".into()));
        rt.frame(0.0);
        rt.frame(0.0);
        assert_eq!(rt.state.bottoms, [true], "a view run rebuilding the scroll reports nothing new");
        let Some((x, y)) = rt.find("scroll") else { panic!("no scroll") };
        rt.pointer_move(x, y);
        rt.wheel(x, y, 300.0);
        for _ in 0..60 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.bottoms, [true, false], "leaving the bottom is a change");
    }

    #[test]
    fn content_height_is_the_roots_and_a_card_measures_itself() {
        let mut rt = Runtime::new(Snapshot("A line.".to_owned()), shot, (300.0, 4000.0), Env::new(true, 2.0));
        rt.frame(0.0);
        assert_eq!(rt.content_height(), 4000.0, "the root fills the viewport");
        let card = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("card")).map(|e| e.rect[3]).unwrap_or_default();
        assert!(card > 32.0 && card < 100.0, "the card is its padding and one line: {card}");
        let png = picture("A line.", 300.0, 2.0).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(png.size(), (600, (card * 2.0).ceil() as u32), "the picture is the card at twice its size");
    }
}
