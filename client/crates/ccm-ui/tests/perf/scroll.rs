//! The transcript's scroll gate: a hard flick down a 2,000-turn session. One test runs both sessions in turn, so the
//! two never share the cores while they time.

use std::collections::BTreeSet;
use std::fmt;

use ccm_ui::State;
use rune::Runtime;

use crate::timing::{FRAME_120, Report, best_of, timed_frame};
use crate::{LONG, SCROLL, WINDOW, counters, opened, scroll_y, wheel_to_top};

pub const FRAMES: usize = 400;
const WARM_FRAMES: usize = 30;
/// Points per frame: 28,800 pt/s at 120 fps.
const FLICK: f32 = 240.0;
pub const P90_MS: f64 = 8.0;
/// View runs in under a tenth of the frames: scrolling is Rune's alone, and a geometry handler or `poll` that reported
/// a change every frame would run the view on each.
pub const MAX_VIEWS: u64 = FRAMES as u64 / 10;
/// Row bodies built per frame, on average, at most, and per distinct row presented: each row is built once as it
/// scrolls in, never again while it stays mounted.
pub const MAX_ROWS_PER_FRAME: f64 = 4.0;
const MAX_BUILDS_PER_ROW: f64 = 1.1;

/// The sessions the gate flicks (`long-session`'s and `torture-formatting`'s 2,000-turn ones) and the distinct rows
/// each flick must present. The torture session's rows average about 165 pt, so its 96,000 pt pass fewer of them.
const SESSIONS: [(&str, u32, usize); 2] = [("long-session", LONG, 1000), ("torture-formatting", 0xb02, 500)];

struct Flick {
    moved: f32,
    presented: usize,
    /// Rows between the first and the last presented that never were.
    skipped: usize,
    views: u64,
    rows: u64,
    shaped: u32,
    commits: u64,
}

impl fmt::Display for Flick {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let per = |n: f64| n / FRAMES as f64;
        write!(
            f,
            "moved {:.0} pt; {} rows presented; {} views; {:.2} rows built, {:.2} shaped, {:.2} commits per frame",
            self.moved,
            self.presented,
            self.views,
            per(self.rows as f64),
            per(f64::from(self.shaped)),
            per(self.commits as f64),
        )
    }
}

/// The transcript rows on screen.
fn presented(rt: &Runtime<State>) -> impl Iterator<Item = String> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting && e.visible[3] > 0.0 && e.path.contains("/reading-column/"))
        .filter_map(|e| e.key.filter(|k| k.starts_with("turn:") || k.starts_with("forks:") || k.starts_with("origin:")))
}

fn flick(scenario: &str, id: u32) -> Report<Flick> {
    let (_backend, mut rt) = opened(scenario, id, WINDOW);
    wheel_to_top(&mut rt);
    let Some((x, y)) = rt.find(SCROLL) else { panic!("no {SCROLL}") };
    for _ in 0..WARM_FRAMES {
        rt.frame(FRAME_120);
    }
    let start_y = scroll_y(&rt);
    let (views, rows, shaped, commits) = counters(&rt);
    let mut seen = BTreeSet::new();
    let mut times = Vec::with_capacity(FRAMES);
    for _ in 0..FRAMES {
        rt.wheel(x, y, -FLICK);
        times.push(timed_frame(&mut rt, FRAME_120));
        seen.extend(presented(&rt));
    }
    let (views2, rows2, shaped2, commits2) = counters(&rt);
    let at: Vec<usize> =
        rt.state.transcript_view().rows().iter().enumerate().filter(|(_, r)| seen.contains(&r.key)).map(|(i, _)| i).collect();
    let span = at.last().map_or(0, |last| last + 1 - at[0]);
    assert_eq!(rt.paint_keep_mismatches(), 0, "{scenario}: a kept paint differed");
    let detail = Flick {
        moved: scroll_y(&rt) - start_y,
        presented: seen.len(),
        skipped: span - at.len(),
        views: views2 - views,
        rows: rows2 - rows,
        shaped: shaped2 - shaped,
        commits: commits2 - commits,
    };
    Report::new(times, detail)
}

fn holds(scenario: &str, min_presented: usize, best: &Report<Flick>) {
    let run = &best.detail;
    assert!(best.at(90) < P90_MS, "{scenario}: p90 {:.2} ms", best.at(90));
    let distance = FLICK * FRAMES as f32;
    assert!((run.moved - distance).abs() <= distance / 100.0, "{scenario}: the wheel stalled, moved {} of {distance}", run.moved);
    assert!(run.presented >= min_presented, "{scenario}: {} rows presented", run.presented);
    assert_eq!(run.skipped, 0, "{scenario}: rows the flick passed were never presented");
    assert!(run.views < MAX_VIEWS, "{scenario}: {} view runs in {FRAMES} frames", run.views);
    let per_frame = run.rows as f64 / FRAMES as f64;
    assert!(per_frame <= MAX_ROWS_PER_FRAME, "{scenario}: {per_frame:.2} rows built a frame");
    let per_row = run.rows as f64 / run.presented as f64;
    assert!(per_row <= MAX_BUILDS_PER_ROW, "{scenario}: {per_row:.2} builds a row presented");
}

#[test]
#[ignore = "perf: make perf-client"]
fn a_fast_scroll_down_a_two_thousand_turn_session_stays_under_8ms_p90() {
    for (scenario, id, min_presented) in SESSIONS {
        holds(scenario, min_presented, &best_of(scenario, P90_MS, || flick(scenario, id)));
    }
}
