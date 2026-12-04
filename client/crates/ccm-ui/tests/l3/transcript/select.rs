//! One selection across the transcript: a drag from one Markdown reply into the next crosses the prompt between them,
//! and ⌘C copies all of it. Each reply's Markdown would be a selection of its own without `selection_group(false)`
//! (rune-kit's `selectable` groups its document), so this guards the transcript's one group.

use rune::{Key, KeyEvent, Mods, clipboard};

use super::{FRAME, first_idle, idle_with, opened, reply, user};

/// The rect of the drawn text that says `says`.
fn text_rect(rt: &rune::Runtime<ccm_ui::State>, says: &str) -> [f32; 4] {
    let found = rt.elements().into_iter().filter(|e| !e.exiting).find(|e| e.text.as_deref().is_some_and(|t| t.contains(says)));
    found.map(|e| e.rect).unwrap_or_else(|| panic!("nothing says {says:?}"))
}

#[test]
fn a_drag_across_two_replies_copies_both_and_the_prompt_between() {
    let turns = vec![
        user("u1", "Start."),
        reply("a1", "Alpha opens the first reply."),
        user("u2", "Between the replies."),
        reply("a2", "Omega closes the second reply."),
    ];
    let (_backend, mut rt) = opened(idle_with(turns), first_idle(), ccm_ui::tokens::WINDOW);
    let board = clipboard::memory();
    rt.use_clipboard(&board);
    let [x0, y0, _, h0] = text_rect(&rt, "Alpha opens");
    let [x1, y1, w1, h1] = text_rect(&rt, "Omega closes");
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
    assert!(!copied.contains("opus-4-5"), "labels are not copied: {copied:?}");
}
