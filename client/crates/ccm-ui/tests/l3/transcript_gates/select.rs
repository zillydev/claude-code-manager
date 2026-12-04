//! One drag-selection across every body surface: from a prompt's bubble through a reply's Markdown and a shell card's
//! command and output into the next prompt, copied with ⌘C through the clipboard (not Rune's drawn join). Bodies copy;
//! labels (times, the model, the tool's name, the parts' rows) never do.

use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use ccm_ui::State;
use rune::{Key, KeyEvent, Mods, Runtime, clipboard};

use crate::session_rows::ns;
use crate::support::{data, settle, sid};
use crate::transcript::{FRAME, first_idle, idle_with, opened};

/// `cards`' Claude prompt "Run the tests.", its reply cut to its closing Markdown then its first shell card, and the
/// next prompt.
pub fn across_surfaces() -> Vec<Turn> {
    let d = data("cards");
    let Some(t) = d.transcripts.get(&sid(&ns(0xe01))) else { panic!("no cards session") };
    let says = |at: usize, s: &str| matches!(&t.turns[at].kind, TurnKind::User { text, .. } if text == s);
    let Some(at) = (0..t.turns.len()).find(|&i| says(i, FIRST)) else { panic!("no {FIRST:?}") };
    assert!(says(at + 2, NEXT), "{NEXT:?} follows {FIRST:?}'s reply");
    let mut reply = t.turns[at + 1].clone();
    let TurnKind::Assistant { blocks, .. } = &mut reply.kind else { panic!("{FIRST:?} has no reply") };
    let prose = blocks.iter().rfind(|b| matches!(b, Block::Text { .. })).cloned();
    let shell = blocks.iter().find(|b| matches!(b, Block::ToolCall { name, .. } if name == "Bash")).cloned();
    let (Some(prose), Some(shell)) = (prose, shell) else { panic!("{FIRST:?}'s reply has no prose or shell card") };
    *blocks = vec![prose, shell];
    vec![t.turns[at].clone(), reply, t.turns[at + 2].clone()]
}

pub const FIRST: &str = "Run the tests.";
pub const NEXT: &str = "Look around.";

/// The rect of the drawn text that says exactly `says`.
fn text_rect(rt: &Runtime<State>, says: &str) -> [f32; 4] {
    let found = rt.elements().into_iter().filter(|e| !e.exiting && e.visible[3] > 0.0).find(|e| e.text.as_deref() == Some(says));
    found.map(|e| e.rect).unwrap_or_else(|| panic!("nothing says {says:?}"))
}

/// A drag from just inside the start of `FIRST`'s bubble text to just inside the end of `NEXT`'s.
pub fn drag_across(rt: &mut Runtime<State>) {
    let [x0, y0, _, h0] = text_rect(rt, FIRST);
    let [x1, y1, w1, h1] = text_rect(rt, NEXT);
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
    let (_b, mut rt) = opened(idle_with(across_surfaces()), first_idle(), ccm_ui::tokens::WINDOW);
    rt.update(|s, _| s.set_mode("everything"));
    settle(&mut rt);
    let board = clipboard::memory();
    rt.use_clipboard(&board);
    drag_across(&mut rt);
    rt.key(KeyEvent { key: Key::Command('c'), mods: Mods { cmd: true, ..Mods::default() } });
    rt.frame(FRAME);
    let copied = board.text().map(|t| t.to_string()).unwrap_or_default();
    let bodies = [FIRST, "The tests pass; the dev server runs as b7k2.", "# Run the core tests", SHELL, "1 ignored", NEXT];
    let mut from = 0;
    for body in bodies {
        let Some(at) = copied[from..].find(body) else { panic!("{body:?} missing after byte {from} of {copied:?}") };
        from += at + body.len();
    }
    assert_eq!(copied.matches(SHELL).count(), 1, "the card's summary is its header's label: {copied:?}");
    for label in ["AM", "PM", "opus-4-5", "max", "Bash", "copy id", "▾"] {
        assert!(!copied.contains(label), "the label {label:?} was copied: {copied:?}");
    }
}

/// The shell card's command, drawn as its summary and in its script.
const SHELL: &str = "cargo test -p ccm-core 2>&1 | tail -3";

/// How far inside a text's ends the drag starts and stops.
const INSIDE: f32 = 1.0;
