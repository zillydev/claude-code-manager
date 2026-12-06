//! The client's perf gates, every frame timed with `Instant` around `rt.frame` as Rune times its own lists
//! (`el/virtual_rows_tests.rs:953-971`): a fast scroll down 2,000 turns, a streamed reply, global and in-session find,
//! and the footprint a second window and window churn add. Every test is `#[ignore = "perf: make perf-client"]`: run
//! them one at a time (`-- --ignored --test-threads=1`) under the heavy-test lock, since load on the machine moves p90.

#![allow(clippy::unwrap_used, clippy::expect_used)]

// The L3 suite's runtime helpers: this binary opens sessions through the same input paths.
#[allow(dead_code, unused_imports)]
#[path = "../l3/support.rs"]
mod support;

mod find;
mod memory;
mod scroll;
mod stream;
mod timing;

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_ui::State;
use rune::Runtime;

use support::{click, reveal, runtime_with, settle};
use timing::FRAME_120;

/// The window the gates run in, as the spec's.
pub const WINDOW: (f32, f32) = (1280.0, 800.0);
pub const SCROLL: &str = "transcript-scroll";
pub const ROWS: &str = "reading-column";
/// `long-session`'s 2,000-turn session.
pub const LONG: u32 = 0xa01;

pub fn ns(n: u32) -> String {
    format!("{n:08x}-5e55-4000-8000-{n:012x}")
}

/// `scenario`'s session `id` opened from the list in a `size` window, dark, its landing settled.
pub fn opened(scenario: &str, id: u32, size: (f32, f32)) -> (Arc<FakeBackend>, Runtime<State>) {
    let Some(backend) = FakeBackend::scenario(scenario).map(Arc::new) else { panic!("no fake scenario {scenario:?}") };
    let mut rt = runtime_with(Arc::clone(&backend), size, true);
    let key = format!("session:{}", ns(id));
    reveal(&mut rt, &key);
    click(&mut rt, &key);
    settle(&mut rt);
    (backend, rt)
}

/// How far the rows are scrolled from their top.
pub fn scroll_y(rt: &Runtime<State>) -> f32 {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(ROWS)).map_or(0.0, |e| e.scrolled[1])
}

/// Wheels of 100,000 pt, a frame each, until the first row shows (at most 40).
pub fn wheel_to_top(rt: &mut Runtime<State>) {
    let Some((x, y)) = rt.find(SCROLL) else { panic!("no {SCROLL}") };
    rt.pointer_move(x, y);
    for _ in 0..40 {
        rt.wheel(x, y, 100_000.0);
        rt.frame(FRAME_120);
        if rt.state.transcript_view().scroll.first_visible() == Some(0) && scroll_y(rt) <= 0.5 {
            return;
        }
    }
    panic!("the transcript never reached its top");
}

/// Wheels of 100,000 pt the other way until the transcript rests at its bottom (at most 40).
pub fn wheel_to_bottom(rt: &mut Runtime<State>) {
    let Some((x, y)) = rt.find(SCROLL) else { panic!("no {SCROLL}") };
    rt.pointer_move(x, y);
    for _ in 0..40 {
        rt.wheel(x, y, -100_000.0);
        rt.frame(FRAME_120);
        if rt.scroll_at_bottom(SCROLL) == Some(true) {
            return;
        }
    }
    panic!("the transcript never reached its bottom");
}

/// View runs, row bodies built, text runs shaped and commits so far.
pub fn counters(rt: &Runtime<State>) -> (u64, u64, u32, u64) {
    (rt.state.view_stats.views(), rt.state.view_stats.rows_built(), rt.text.shaped, rt.stats.commits)
}
