//! One selection across the transcript: a drag from one Markdown reply into the next crosses the prompt between them,
//! and ⌘C copies all of it. Each reply's Markdown would be a selection of its own without `selection_group(false)`
//! (rune-kit's `selectable` groups its document), so this guards the transcript's one group. A drag may start in the
//! group's whitespace beside the text, not only on a glyph.

use rune::{Key, KeyEvent, Mods, clipboard};

use super::{FRAME, opened};
use crate::support::{Seed, rect};

/// The rect of the drawn text that says `says`.
fn text_rect(rt: &rune::Runtime<ccm_ui::WindowShell>, says: &str) -> [f32; 4] {
    let found = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.contains("/blocks/"))
        .find(|e| e.text.as_deref().is_some_and(|t| t.contains(says)));
    found.map(|e| e.rect).unwrap_or_else(|| panic!("nothing says {says:?}"))
}

#[test]
fn a_drag_across_two_replies_copies_both_and_the_prompt_between() {
    // `shapes/select`: two short replies with a prompt between them.
    let mut app = opened(Seed::new(), "shapes/select");
    let rt = &mut app.rt;
    let board = clipboard::memory();
    rt.use_clipboard(&board);
    let [x0, y0, _, h0] = text_rect(rt, "Alpha opens");
    let [x1, y1, w1, h1] = text_rect(rt, "Omega closes");
    let (from, to) = ((x0 + 1.0, y0 + h0 / 2.0), (x1 + w1 - 1.0, y1 + h1 / 2.0));
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    rt.frame(FRAME);
    rt.pointer_move(to.0, to.1);
    rt.frame(FRAME);
    rt.pointer_up(to.0, to.1);
    rt.frame(FRAME);
    let selected = rt.selected_text().unwrap_or_default();
    assert!(selected.contains("Alpha") && selected.contains("Omega"), "the drag spans both replies: {selected:?}");
    rt.key(KeyEvent { key: Key::Command('c'), mods: Mods { cmd: true, ..Mods::default() } });
    rt.frame(FRAME);
    let copied = board.text().map(|t| t.to_string()).unwrap_or_default();
    for part in ["Alpha opens the first reply.", "Between the replies.", "Omega closes the second reply"] {
        assert!(copied.contains(part), "{part:?} missing from {copied:?}");
    }
    assert!(!copied.contains("Haiku 5.5"), "labels are not copied: {copied:?}");
}

#[test]
fn a_drag_from_the_empty_space_beside_a_paragraph_selects_its_text_and_a_click_there_clears_it() {
    let mut app = opened(Seed::new(), "shapes/select");
    let rt = &mut app.rt;
    let [px, py, pw, ph] = text_rect(rt, "Alpha opens");
    let column = rect(rt, ccm_ui::views::transcript::ROWS);
    let (from, to) = ((px - 8.0, py + ph / 2.0), (px + pw - 1.0, py + ph / 2.0));
    let inside = |r: [f32; 4], (x, y): (f32, f32)| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3];
    assert!(inside(column, from), "{from:?} lies in reading-column at {column:?}");
    let under: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.text.is_some() && inside(e.rect, from)).collect();
    assert!(under.is_empty(), "{from:?} is empty space, not text: {:?}", under.iter().map(|e| &e.path).collect::<Vec<_>>());

    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    rt.frame(FRAME);
    rt.pointer_move(to.0, to.1);
    rt.frame(FRAME);
    rt.pointer_up(to.0, to.1);
    rt.frame(FRAME);
    let selected = rt.selected_text().unwrap_or_default();
    assert_eq!(selected.trim_end(), "Alpha opens the first reply.", "a drag from the whitespace selects from the paragraph's start");

    rt.pointer_down(from.0, from.1);
    rt.frame(FRAME);
    rt.pointer_up(from.0, from.1);
    rt.frame(FRAME);
    assert_eq!(rt.selected_text().filter(|t| !t.is_empty()), None, "a bare click in the whitespace clears the selection");
}
