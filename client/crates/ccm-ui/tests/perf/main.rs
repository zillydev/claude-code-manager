//! The client's perf gates on `RealBackend` (`TestApp`), every frame timed with `Instant` around `rt.frame` as Rune
//! times its own lists (`el/virtual_rows_tests.rs:953-971`): a fast scroll down 2,000 turns, a reply `ccm-replay`
//! streams, global and in-session find, and the footprint a second window and window churn add. Every test is
//! `#[ignore = "perf: make perf-client"]`: run them one at a time (`-- --ignored --test-threads=1`) under the heavy-test
//! lock, since load on the machine moves p90.

#![allow(clippy::unwrap_used, clippy::expect_used)]

// The offline target's runtime helpers: this binary opens sessions through the same input paths.
#[allow(dead_code, unused_imports)]
#[path = "../offline/support.rs"]
mod support;
#[allow(dead_code, unused_imports)]
#[path = "../support/mod.rs"]
mod test_app;

mod find;
mod memory;
mod scroll;
mod stream;
mod timing;

use ccm_ui::State;
use rune::Runtime;

use support::{Seed, TestApp, click, reveal, settle};
use test_app::fixtures::repeated;
use test_app::long_session;
use timing::FRAME_120;

/// The window the gates run in, as the spec's.
pub const WINDOW: (f32, f32) = (1280.0, 800.0);
pub const SCROLL: &str = "transcript-scroll";
pub const ROWS: &str = "reading-column";
/// The generated 2,000-turn session: `claude-edit-diff`'s turn repeated.
pub const LONG: &str = "long";
/// `torture-formatting`'s two turns repeated a thousand times.
pub const TORTURE: &str = "torture";

/// A copy of the store holding both generated 2,000-turn sessions, in a `size` window.
pub fn long_seed(size: (f32, f32)) -> Seed {
    Seed::new().size(size).copy(|root, ids| {
        ids.insert(LONG.into(), long_session(root, 2_000));
        ids.insert(TORTURE.into(), repeated(root, "torture-formatting", 1_000, 0xffff_fffe));
    })
}

/// Fixture `name` opened from the list in a `size` window, dark, its landing settled.
pub fn opened(name: &str, size: (f32, f32)) -> TestApp {
    opened_in(long_seed(size), name)
}

/// `seed` started with fixture `name` opened from the list and its landing settled.
pub fn opened_in(seed: Seed, name: &str) -> TestApp {
    let mut app = seed.start();
    let id = app.id(name).to_owned();
    let key = format!("session:{id}");
    reveal(&mut app.rt, &key);
    click(&mut app.rt, &key);
    app.pump_until(&format!("{name}'s transcript"), |rt| {
        rt.state.transcript_view().session().is_some_and(|s| s.as_str() == id) && !rt.state.transcript_view().turns().is_empty()
    });
    settle(&mut app.rt);
    app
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
