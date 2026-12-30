//! One drag-selection across every body surface: from a prompt's bubble through a reply's shell card's command and
//! output and its Markdown into the next prompt, copied with ⌘C through the clipboard (not Rune's drawn join). Bodies
//! copy; labels (times, the model, the parts' rows) never do. Over `shapes/alphas`' second exchange.

use ccm_ui::WindowShell;
use rune::{Key, KeyEvent, Mods, Runtime, clipboard};

use crate::support::{Seed, messages, settle};
use crate::transcript::{FRAME, opened};

/// The session the drag runs through.
pub const ACROSS: &str = "shapes/alphas";

/// The second prompt and the third: the drag starts in the one and ends in the other.
pub fn ends() -> (String, String) {
    let prompts: Vec<String> = messages(ACROSS).into_iter().filter(|m| m.user).map(|m| m.text).collect();
    (prompts[1].clone(), prompts[2].clone())
}

/// The rect of the drawn text that says exactly `says`.
fn text_rect(rt: &Runtime<WindowShell>, says: &str) -> [f32; 4] {
    let found = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.visible[3] > 0.0 && e.path.contains("/bubble/"))
        .find(|e| e.text.as_deref() == Some(says));
    found.map(|e| e.rect).unwrap_or_else(|| panic!("nothing says {says:?}"))
}

/// A drag from just inside the start of the second prompt's bubble text to just inside the end of the third's.
pub fn drag_across(rt: &mut Runtime<WindowShell>) {
    let (first, next) = ends();
    let [x0, y0, _, h0] = text_rect(rt, &first);
    let [x1, y1, w1, h1] = text_rect(rt, &next);
    let (from, to) = ((x0 + INSIDE, y0 + h0 / 2.0), (x1 + w1 - INSIDE, y1 + h1 / 2.0));
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    rt.frame(FRAME);
    rt.pointer_move(to.0, to.1);
    rt.frame(FRAME);
    rt.pointer_up(to.0, to.1);
    rt.frame(FRAME);
}

#[test]
fn a_drag_from_a_prompt_through_a_reply_and_a_card_into_the_next_prompt_copies_every_body_and_no_label() {
    let mut app = opened(Seed::new(), ACROSS);
    let rt = &mut app.rt;
    rt.update(|s, _| s.session_mut().set_mode("everything"));
    settle(rt);
    let board = clipboard::memory();
    rt.use_clipboard(&board);
    drag_across(rt);
    rt.key(KeyEvent { key: Key::Command('c'), mods: Mods { cmd: true, ..Mods::default() } });
    rt.frame(FRAME);
    let copied = board.text().map(|t| t.to_string()).unwrap_or_default();
    let (first, next) = ends();
    let bodies = [first.as_str(), "alpha.txt", "beta.txt", "Listed.", next.as_str()];
    let mut from = 0;
    for body in bodies {
        let Some(at) = copied[from..].find(body) else { panic!("{body:?} missing after byte {from} of {copied:?}") };
        from += at + body.len();
    }
    for label in ["AM", "PM", "Haiku 5.5", "copy id", "▾"] {
        assert!(!copied.contains(label), "the label {label:?} was copied: {copied:?}");
    }
}

/// How far inside a text's ends the drag starts and stops.
const INSIDE: f32 = 1.0;
