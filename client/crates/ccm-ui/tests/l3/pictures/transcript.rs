//! The transcript's picture cases: `long-session` at its newest turn and scrolled up (the jump buttons over it),
//! `torture-formatting`'s renderer torture at its end and scrolled to each stress row (the huge code block, the wide
//! tables, deep nesting, nested quotes and lists, RTL, emoji, the 20,000-char prompt and 12,000-char token, the long
//! URLs, the empty and blank prompts), and the `cards` scenario's Claude and Agy sessions at their end and part way up, every turn
//! kind the transcript draws.

use ccm_core::fake::ScenarioData;
use ccm_ui::State;
use rune::Runtime;

use super::Case;
use crate::session_rows::ns;
use crate::support::{click, rect, reveal, settle};

pub const CASES: [Case; 18] = [
    Case { name: "transcript-long", scenario: "long-session", data: plain, setup: long, shows: &["transcript-scroll"], sidebar: false },
    Case {
        name: "transcript-scrolled",
        scenario: "long-session",
        data: plain,
        setup: long_scrolled,
        shows: &["jump-top", "jump-latest"],
        sidebar: false,
    },
    Case {
        name: "transcript-torture",
        scenario: "torture-formatting",
        data: plain,
        setup: torture,
        shows: &["transcript-scroll"],
        sidebar: false,
    },
    torture_at("transcript-torture-code", torture_code),
    torture_at("transcript-torture-table", torture_table),
    torture_at("transcript-torture-cells", torture_cells),
    torture_at("transcript-torture-nesting", torture_nesting),
    torture_at("transcript-torture-mixed", torture_mixed),
    torture_at("transcript-torture-quote", torture_quote),
    torture_at("transcript-torture-rtl", torture_rtl),
    torture_at("transcript-torture-prompt", torture_prompt),
    torture_at("transcript-torture-long", torture_long),
    torture_at("transcript-torture-urls", torture_urls),
    torture_at("transcript-torture-empty", torture_empty),
    Case { name: "transcript-cards-claude", scenario: "cards", data: plain, setup: claude, shows: &["transcript-scroll"], sidebar: false },
    Case {
        name: "transcript-cards-claude-mid",
        scenario: "cards",
        data: plain,
        setup: claude_mid,
        shows: &["transcript-scroll"],
        sidebar: false,
    },
    Case { name: "transcript-cards-agy", scenario: "cards", data: plain, setup: agy, shows: &["transcript-scroll"], sidebar: false },
    Case {
        name: "transcript-cards-agy-mid",
        scenario: "cards",
        data: plain,
        setup: agy_mid,
        shows: &["transcript-scroll"],
        sidebar: false,
    },
];

const fn torture_at(name: &'static str, setup: fn(&mut Runtime<State>, (f32, f32))) -> Case {
    Case { name, scenario: "torture-formatting", data: plain, setup, shows: &["transcript-scroll"], sidebar: false }
}

pub(super) fn plain(_: &mut ScenarioData) {}

/// Opens session `n` from the list and lets its transcript land at its end.
pub(super) fn open(rt: &mut Runtime<State>, n: u32) {
    let key = format!("session:{}", ns(n));
    reveal(rt, &key);
    click(rt, &key);
    settle(rt);
}

/// Wheels the transcript up by `dy` points.
pub(super) fn up(rt: &mut Runtime<State>, dy: f32) {
    let Some((x, y)) = rt.find("transcript-scroll") else { panic!("no transcript") };
    rt.pointer_move(x, y);
    rt.wheel(x, y, dy);
    settle(rt);
}

fn long(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xa01);
}

fn long_scrolled(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xa01);
    up(rt, SCROLLED);
}

fn torture(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xb01);
}

fn torture_code(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xb01);
    to_top(rt);
}

fn torture_table(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xb01);
    to_text(rt, "Now a wide table.");
}

fn torture_cells(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xb01);
    to_text(rt, "And one wide by its cells.");
}

fn torture_nesting(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xb01);
    to_text(rt, "Nest it deeply.");
}

fn torture_mixed(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xb01);
    to_text(rt, "Mix quotes and lists.");
}

fn torture_quote(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xb01);
    to_text(rt, "Quote a long passage.");
}

fn torture_rtl(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xb01);
    to_text(rt, "مرحبا!");
}

fn torture_prompt(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xb01);
    to_text(rt, "xxxxxxxxxx");
}

fn torture_long(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xb01);
    to_text(rt, "A long unbroken token");
}

fn torture_urls(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xb01);
    to_text(rt, "404?");
}

fn torture_empty(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xb01);
    to_text(rt, "(That prompt was empty.)");
}

fn claude(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xe01);
}

fn claude_mid(rt: &mut Runtime<State>, (_, h): (f32, f32)) {
    open(rt, 0xe01);
    up(rt, h * PAGES);
}

fn agy(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xe02);
}

fn agy_mid(rt: &mut Runtime<State>, (_, h): (f32, f32)) {
    open(rt, 0xe02);
    up(rt, h * PAGES);
}

/// Wheels the transcript up a page at a time from where it is until a text containing `needle` is drawn, and brings
/// that text a quarter of the way down the viewport (the row above it in view too), as a reader scrolls back to a turn.
pub(super) fn to_text(rt: &mut Runtime<State>, needle: &str) {
    let [_, top, _, h] = rect(rt, "transcript-scroll");
    for _ in 0..TRIES {
        let found =
            rt.elements().into_iter().find(|e| !e.exiting && e.visible[3] > 0.0 && e.text.as_deref().is_some_and(|t| t.contains(needle)));
        if let Some(e) = found {
            up(rt, top + h * LAND - e.rect[1]);
            return;
        }
        up(rt, h * PAGE);
    }
    panic!("{needle:?} never scrolled into view");
}

/// Wheels the transcript to its very top.
fn to_top(rt: &mut Runtime<State>) {
    for _ in 0..TRIES {
        if rt.state.transcript_view().scroll.at_top() {
            return;
        }
        up(rt, TO_TOP);
    }
    panic!("the transcript never reached its top");
}

/// How far the scrolled cases wheel up: well off the bottom, short of the top.
const SCROLLED: f32 = 2400.0;
const PAGES: f32 = 1.5;
/// Pages a search wheels before giving up; the torture session's stress rows lie within a few dozen pages of its end.
const TRIES: usize = 100;
/// One wheel towards the top, past any session's height.
const TO_TOP: f32 = 1.0e6;
/// A page, less a little so no text is skipped between two pages.
const PAGE: f32 = 0.8;
/// Where in the viewport the text a search finds lands, as a fraction of its height from the top.
const LAND: f32 = 0.25;
