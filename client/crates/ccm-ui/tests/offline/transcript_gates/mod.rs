//! The transcript's exit gates beside `tests/perf/scroll.rs`: no drift of the reader's place across a width change (I5), the
//! bottom kept through a resize, a fast fractional scroll over the captured card sessions and the torture session with
//! every kept paint checked, and one drag-selection across every body surface copied with ⌘C. Helpers to place the reader and
//! read the first block on screen.

mod drift;
pub mod select;
mod strict;

use ccm_ui::WindowShell;
use rune::Runtime;

use crate::support::{Seed, TestApp, rect, settle};
use crate::transcript::{FRAME, SCROLL, at_bottom, opened};
use ccm_ui::views::transcript::ROWS;

/// The block the reader's place is measured by, named by its row and its path inside the row, and its top below the
/// viewport's.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub id: String,
    pub y: f32,
}

/// The first block on screen, found as CSS scroll anchoring finds its anchor: in tree order, the first element the
/// viewport shows, descending into any that starts above the viewport's top, down to one that starts inside it or to
/// a leaf. A leaf drawing no text (a rule, a marker's box) and a list item's marker are skipped: the reader's place is
/// the text they read.
pub fn first_shown(rt: &Runtime<WindowShell>) -> Shown {
    let all = rt.elements();
    let [_, top, _, h] = rect(rt, SCROLL);
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); all.len()];
    for (i, e) in all.iter().enumerate() {
        if let Some(p) = e.parent.filter(|_| !e.exiting && !e.virtual_extent) {
            kids[p].push(i);
        }
    }
    // A list item's marker is not the reader's place (CSS never anchors on a `::marker`): rune-kit's text marker is
    // stretched as tall as its item, so it would read as a block above everything the item holds.
    let marker = |i: usize| all[i].parent.is_some_and(|p| all[p].role == "listitem" && kids[p].first() == Some(&i));
    let shows = |i: usize| {
        let [_, y, w, eh] = all[i].rect;
        !marker(i) && w > 0.0 && eh > 0.0 && y + eh > top + EDGE && y < top + h && all[i].opacity > 0.0
    };
    let Some(rows) = all.iter().position(|e| !e.exiting && e.key.as_deref() == Some(ROWS)) else { panic!("no {ROWS}") };
    let Some(at) = walk(rows, top, &kids, &shows, &|i| all[i].rect[1], &|i| all[i].text.is_some()) else {
        panic!("no transcript block on screen")
    };
    let e = &all[at];
    let Some(row) = e.path.find("/turn:").or_else(|| e.path.find("/forks:")).or_else(|| e.path.find("/origin:")) else {
        panic!("{} is not in a row", e.path)
    };
    Shown { id: e.path[row + 1..].to_owned(), y: e.rect[1] - top }
}

/// Under `parent`, the first child shown that starts inside the view, or the block found inside the first that starts
/// above it (that child itself when nothing inside it shows).
fn walk(
    parent: usize,
    top: f32,
    kids: &[Vec<usize>],
    shows: &dyn Fn(usize) -> bool,
    y: &dyn Fn(usize) -> f32,
    says: &dyn Fn(usize) -> bool,
) -> Option<usize> {
    for &child in kids[parent].iter().filter(|&&c| shows(c)) {
        let inner = !kids[child].is_empty();
        if y(child) < top - EDGE && inner {
            return Some(walk(child, top, kids, shows, y, says).unwrap_or(child));
        }
        if inner || says(child) {
            return Some(child);
        }
    }
    None
}

/// Where block `id` sits below the viewport's top now.
fn place(rt: &Runtime<WindowShell>, id: &str) -> Option<f32> {
    let [_, top, ..] = rect(rt, SCROLL);
    let tail = format!("/{id}");
    rt.elements().into_iter().find(|e| !e.exiting && e.path.ends_with(&tail)).map(|e| e.rect[1] - top)
}

/// Runs frames until nothing animates `SETTLED` times running, checking on every one that the block `was` names is still
/// where it was within half a point. The idle frames deliver the first's layout reports (the viewport's width, which the
/// rows' Markdown is laid out for) and step the scroll past the anchor's own move, so the next change anchors afresh.
pub fn holds_each_frame(rt: &mut Runtime<WindowShell>, was: &Shown, what: &str) {
    let mut idle = 0;
    for frame in 0..MAX_FRAMES {
        let busy = rt.frame(FRAME);
        let now = place(rt, &was.id);
        assert!(now.is_some_and(|y| (y - was.y).abs() <= DRIFT), "{what}, frame {frame}: {} moved from {} to {now:?}", was.id, was.y);
        idle = if busy { 0 } else { idle + 1 };
        if idle == SETTLED {
            return;
        }
    }
}

/// Wheels the transcript by `dy` (positive scrolls up) at its centre and lets it rest.
pub fn wheel(rt: &mut Runtime<WindowShell>, dy: f32) {
    let [x, y, w, h] = rect(rt, SCROLL);
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.wheel(x + w / 2.0, y + h / 2.0, dy);
    settle(rt);
}

/// Wheels to the very top, then down `fraction` of the rows' laid-out height, in viewport-sized steps so the rows on
/// the way are measured.
pub fn to_fraction(rt: &mut Runtime<WindowShell>, fraction: f32) {
    to_top(rt);
    let Some(total) = rt.state.session().transcript_view().scroll.content_h() else { panic!("no rows laid out") };
    let [.., h] = rect(rt, SCROLL);
    let mut left = total * fraction;
    while left > 0.0 {
        let step = left.min(h);
        wheel(rt, -step);
        left -= step;
    }
    assert!(!at_bottom(rt), "{fraction} of the way down is the bottom, which follows the end rather than holding");
}

/// Wheels to the very top.
pub fn to_top(rt: &mut Runtime<WindowShell>) {
    for _ in 0..TRIES {
        if rt.state.session().transcript_view().scroll.at_top() {
            return;
        }
        wheel(rt, TO_TOP);
    }
    panic!("the transcript never reached its top");
}

/// A few wheel steps up and down, so Rune scrolls rows it kept from before a width change: a kept paint from an old
/// width would differ and fail the runtime's strict check.
pub fn nudge(rt: &mut Runtime<WindowShell>) {
    for dy in [NUDGE, NUDGE, -NUDGE, -NUDGE] {
        wheel(rt, dy);
    }
    assert_eq!(rt.paint_keep_mismatches(), 0, "a kept paint differed after the width change");
}

/// Fixture `name`'s session, opened from the list at `size`.
pub fn session(name: &str, size: (f32, f32)) -> TestApp {
    opened(Seed::new().size(size), name)
}

/// How far a block may move: Rune's anchor holds it exactly, a half point allows for rounding.
const DRIFT: f32 = 0.5;
/// A block whose bottom is this close to the viewport's top is not read as on screen, nor one starting this little
/// above it as starting above it.
const EDGE: f32 = 0.5;
const MAX_FRAMES: usize = 240;
/// Idle frames in a row that settle a width change: Rune anchors a change that comes sooner by the row, not the block.
const SETTLED: usize = 3;
const TO_TOP: f32 = 1.0e7;
const TRIES: usize = 40;
const NUDGE: f32 = 120.0;
