//! The transcript in the window: its view's life, deltas, the scroll that follows the bottom, the mode's rows, the chat
//! sides, one selection across replies, the jump buttons, where a pressed link goes and wide tables. Helpers to open a
//! session and read the drawn rows.

mod actions;
mod branches;
mod capture;
mod cards;
mod deltas;
mod diffs;
mod find;
mod find_diffs;
mod find_focus;
mod find_handoff;
mod find_marks;
mod find_reveal;
mod jump;
mod lane;
mod lifecycle;
mod links;
mod modes;
mod rows;
mod scroll;
mod select;
mod tables;
mod widths;

use ccm_ui::State;
use rune::Runtime;

use crate::support::{Seed, TestApp, click, elements, reveal, settle};
use crate::test_app::long_session;

pub const SCROLL: &str = "transcript-scroll";
pub const FRAME: f64 = 1.0 / 60.0;

/// Presses fixture `name`'s session in the list, waits for its transcript and lets it settle.
pub fn open(app: &mut TestApp, name: &str) {
    let id = app.id(name).to_owned();
    let key = format!("session:{id}");
    reveal(&mut app.rt, &key);
    click(&mut app.rt, &key);
    app.pump_until(&format!("{name}'s transcript"), |rt| {
        rt.state.transcript_view().session().is_some_and(|s| s.as_str() == id) && !rt.state.transcript_view().turns().is_empty()
    });
    settle(&mut app.rt);
}

/// `seed` started with fixture `name` open.
pub fn opened(seed: Seed, name: &str) -> TestApp {
    let mut app = seed.start();
    open(&mut app, name);
    app
}

/// `seed` on a copy holding a 2,000-turn session too, `long`, which it opens.
pub fn long_in(seed: Seed) -> TestApp {
    opened(
        seed.copy(|root, ids| {
            ids.insert("long".into(), long_session(root, 2_000));
        }),
        "long",
    )
}

/// The 2,000-turn session open at the window's opening size.
pub fn long() -> TestApp {
    long_in(Seed::new())
}

/// The drawn rows' keys, top to bottom.
pub fn drawn_rows(rt: &Runtime<State>) -> Vec<(String, [f32; 4])> {
    let mut rows: Vec<(String, [f32; 4])> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.visible[3] > 0.0)
        .filter_map(|e| Some((e.key?, e.rect)))
        .filter(|(k, _)| k.starts_with("turn:"))
        .collect();
    rows.sort_by(|a, b| a.1[1].total_cmp(&b.1[1]));
    rows.dedup_by(|a, b| a.0 == b.0);
    rows
}

/// The viewport's rect.
pub fn viewport(rt: &Runtime<State>) -> [f32; 4] {
    crate::support::rect(rt, SCROLL)
}

/// Wheels the transcript by `dy` (positive scrolls up, towards older turns) and lets it rest.
pub fn wheel(rt: &mut Runtime<State>, dy: f32) {
    let [x, y, w, h] = viewport(rt);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(cx, cy);
    rt.wheel(cx, cy, dy);
    settle(rt);
}

pub fn at_bottom(rt: &Runtime<State>) -> bool {
    rt.scroll_at_bottom(SCROLL) == Some(true)
}

/// The texts drawn under the element keyed `key`.
pub fn texts_under(rt: &Runtime<State>, key: &str) -> Vec<String> {
    elements(rt).texts_under(key).into_iter().map(str::to_owned).collect()
}
