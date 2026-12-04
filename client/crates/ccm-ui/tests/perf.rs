//! The transcript's perf gate: a hard flick down a 2,000-turn session, every frame timed with `Instant` around
//! `rt.frame`, as Rune times its own lists (`el/virtual_rows_tests.rs:953-971`). Its own test binary, which cargo runs
//! after the others, so nothing shares the process or the cores while it times; its one test runs both sessions in
//! turn for the same reason.

#![deny(clippy::unwrap_used, clippy::expect_used)]

// The L3 suite's runtime helpers: this binary opens a session through the same input paths and uses a few of them.
#[allow(dead_code, unused_imports)]
#[path = "l3/support.rs"]
mod support;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use ccm_core::FakeBackend;
use ccm_ui::State;
use rune::Runtime;

use support::{click, reveal, runtime_with, settle};

const FRAMES: usize = 400;
const FRAME_120: f64 = 1.0 / 120.0;
const WARM_FRAMES: usize = 30;
/// Points per frame: 28,800 pt/s at 120 fps.
const FLICK: f32 = 240.0;
const P90_MS: f64 = 8.0;
const ATTEMPTS: usize = 3;
/// The window the gate runs in, as the spec's.
const WINDOW: (f32, f32) = (1280.0, 800.0);
const SCROLL: &str = "transcript-scroll";
const ROWS: &str = "reading-column";
/// View runs in under a tenth of the frames: scrolling is Rune's alone, and a geometry handler or `poll` that reported
/// a change every frame would run the view on each.
const MAX_VIEWS: u64 = FRAMES as u64 / 10;
/// Row bodies built per frame, on average, at most, and per distinct row presented: each row is built once as it
/// scrolls in, never again while it stays mounted.
const MAX_ROWS_PER_FRAME: f64 = 4.0;
const MAX_BUILDS_PER_ROW: f64 = 1.1;

/// The sessions the gate flicks (`long-session`'s and `torture-formatting`'s 2,000-turn ones) and the distinct rows
/// each flick must present. The torture session's rows average about 165 pt, so its 96,000 pt pass fewer of them.
const SESSIONS: [(&str, u32, usize); 2] = [("long-session", 0xa01, 1000), ("torture-formatting", 0xb02, 500)];

struct Run {
    times: Vec<f64>,
    moved: f32,
    presented: usize,
    /// Rows between the first and the last presented that never were.
    skipped: usize,
    views: u64,
    rows: u64,
    shaped: u32,
    commits: u64,
}

impl Run {
    fn at(&self, q: usize) -> f64 {
        self.times[(self.times.len() * q / 100).min(self.times.len() - 1)]
    }
}

fn ns(n: u32) -> String {
    format!("{n:08x}-5e55-4000-8000-{n:012x}")
}

/// `scenario`'s session `id` opened from the list at the gate's window, dark, its landing settled.
fn opened(scenario: &str, id: u32) -> Runtime<State> {
    let Some(backend) = FakeBackend::scenario(scenario) else { panic!("no fake scenario {scenario:?}") };
    let mut rt = runtime_with(Arc::new(backend), WINDOW, true);
    let key = format!("session:{}", ns(id));
    reveal(&mut rt, &key);
    click(&mut rt, &key);
    settle(&mut rt);
    rt
}

/// How far the rows are scrolled from their top.
fn scroll_y(rt: &Runtime<State>) -> f32 {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(ROWS)).map_or(0.0, |e| e.scrolled[1])
}

/// Wheels of 100,000 pt, a frame each, until the first row shows (at most 40).
fn wheel_to_top(rt: &mut Runtime<State>, x: f32, y: f32) {
    for _ in 0..40 {
        rt.wheel(x, y, 100_000.0);
        rt.frame(FRAME_120);
        if rt.state.transcript_view().scroll.first_visible() == Some(0) && scroll_y(rt) <= 0.5 {
            return;
        }
    }
    panic!("the transcript never reached its top");
}

/// The transcript rows on screen.
fn presented(rt: &Runtime<State>) -> impl Iterator<Item = String> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting && e.visible[3] > 0.0 && e.path.contains("/reading-column/"))
        .filter_map(|e| e.key.filter(|k| k.starts_with("turn:") || k.starts_with("forks:") || k.starts_with("origin:")))
}

fn counters(rt: &Runtime<State>) -> (u64, u64, u32, u64) {
    (rt.state.view_stats.views(), rt.state.view_stats.rows_built(), rt.text.shaped, rt.stats.commits)
}

fn flick(scenario: &str, id: u32) -> Run {
    let mut rt = opened(scenario, id);
    let Some((x, y)) = rt.find(SCROLL) else { panic!("no {SCROLL}") };
    rt.pointer_move(x, y);
    wheel_to_top(&mut rt, x, y);
    for _ in 0..WARM_FRAMES {
        rt.frame(FRAME_120);
    }
    let start_y = scroll_y(&rt);
    let (views, rows, shaped, commits) = counters(&rt);
    let mut seen = BTreeSet::new();
    let mut times = Vec::with_capacity(FRAMES);
    for _ in 0..FRAMES {
        rt.wheel(x, y, -FLICK);
        let start = Instant::now();
        rt.frame(FRAME_120);
        times.push(start.elapsed().as_secs_f64() * 1e3);
        seen.extend(presented(&rt));
    }
    let (views2, rows2, shaped2, commits2) = counters(&rt);
    let at: Vec<usize> =
        rt.state.transcript_view().rows().iter().enumerate().filter(|(_, r)| seen.contains(&r.key)).map(|(i, _)| i).collect();
    let span = at.last().map_or(0, |last| last + 1 - at[0]);
    assert_eq!(rt.paint_keep_mismatches(), 0, "{scenario}: a kept paint differed");
    times.sort_by(f64::total_cmp);
    Run {
        times,
        moved: scroll_y(&rt) - start_y,
        presented: seen.len(),
        skipped: span - at.len(),
        views: views2 - views,
        rows: rows2 - rows,
        shaped: shaped2 - shaped,
        commits: commits2 - commits,
    }
}

/// The best of up to three flicks over `scenario`'s session `id` by p90, each printed.
fn best_flick(scenario: &str, id: u32) -> Run {
    let profile = if cfg!(debug_assertions) { "dev (Rune and its text stack at opt-level 2)" } else { "release" };
    let mut runs = Vec::new();
    for attempt in 1..=ATTEMPTS {
        let run = flick(scenario, id);
        let per = |n: f64| n / FRAMES as f64;
        eprintln!(
            "perf {scenario} run {attempt} [{profile}]: p50 {:.2} p90 {:.2} p99 {:.2} max {:.2} ms; moved {:.0} pt; \
             {} rows presented; {} views; {:.2} rows built, {:.2} shaped, {:.2} commits per frame",
            run.at(50),
            run.at(90),
            run.at(99),
            run.times[run.times.len() - 1],
            run.moved,
            run.presented,
            run.views,
            per(run.rows as f64),
            per(f64::from(run.shaped)),
            per(run.commits as f64),
        );
        let passed = run.at(90) < P90_MS;
        runs.push(run);
        if passed {
            break;
        }
    }
    let best = runs.into_iter().min_by(|a, b| a.at(90).total_cmp(&b.at(90)));
    best.unwrap_or_else(|| panic!("no run"))
}

fn holds(scenario: &str, min_presented: usize, best: &Run) {
    assert!(best.at(90) < P90_MS, "{scenario}: p90 {:.2} ms", best.at(90));
    let distance = FLICK * FRAMES as f32;
    assert!((best.moved - distance).abs() <= distance / 100.0, "{scenario}: the wheel stalled, moved {} of {distance}", best.moved);
    assert!(best.presented >= min_presented, "{scenario}: {} rows presented", best.presented);
    assert_eq!(best.skipped, 0, "{scenario}: rows the flick passed were never presented");
    assert!(best.views < MAX_VIEWS, "{scenario}: {} view runs in {FRAMES} frames", best.views);
    let per_frame = best.rows as f64 / FRAMES as f64;
    assert!(per_frame <= MAX_ROWS_PER_FRAME, "{scenario}: {per_frame:.2} rows built a frame");
    let per_row = best.rows as f64 / best.presented as f64;
    assert!(per_row <= MAX_BUILDS_PER_ROW, "{scenario}: {per_row:.2} builds a row presented");
}

#[test]
fn a_fast_scroll_down_a_two_thousand_turn_session_stays_under_8ms_p90() {
    for (scenario, id, min_presented) in SESSIONS {
        holds(scenario, min_presented, &best_flick(scenario, id));
    }
}
