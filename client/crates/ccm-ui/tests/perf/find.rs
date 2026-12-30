//! Find over the generated 2,000-turn sessions on `RealBackend`: global find from Return to its first hits (the store's
//! own scan on its worker, so the gate is the wait a user sees), the in-session search that runs once typing pauses,
//! and ⌘G steps between its matches.

use std::time::Instant;

use ccm_ui::WindowShell;
use rune::{Key, KeyEvent, Mods, Runtime};

use crate::support::{CMD, TALL, TestApp, click, cmd, settle, type_text};
use crate::timing::{FRAME_120, Report, best_of, timed_frame};
use crate::{LONG, WINDOW, long_seed, opened};

const QUERIES: usize = 20;
const STEPS: usize = 60;
const GLOBAL_P90_MS: f64 = 50.0;
const SEARCH_P90_MS: f64 = 50.0;
/// Twice the best p90 measured in the dev profile at load 11 (4.49 ms): a step builds only the rows of the match it
/// leaves and the one it lands on.
const STEP_P90_MS: f64 = 10.0;
/// Frames a query may take to answer before the test gives up on it: the typing pause is 30 of them at 1/120 s.
const MAX_FRAMES: usize = 120;
/// Two queries with different first matches (each copy's prompt ends `Step <n>.`), so each search is told from the
/// last by its hits alone.
const IN_SESSION: [&str; 2] = ["Step 12.", "Step 3."];
/// The query ⌘G steps through: copies 12, 120–129 and 1200–1299, 111 matches.
const STEPPED: &str = "Step 12";
/// Words the generated sessions hold, one global query each.
const WORDS: [&str; QUERIES] = [
    "calc",
    "sum_two",
    "rename",
    "function",
    "sentence",
    "including",
    "renamed",
    "line",
    "Edit",
    "tool",
    "call",
    "Read",
    "Bash",
    "seq",
    "printf",
    "red",
    "plain",
    "Torture",
    "markers",
    "character",
];

/// Return in the Find tab, then frames until the answer's hits are in, for 20 distinct queries: each the time the
/// window's frames took, the store's scan on its worker waited out between them. The wall-clock wait is in the detail.
fn global() -> Report<String> {
    let mut app: TestApp = long_seed(TALL).start();
    cmd(&mut app.rt, '3');
    let (mut times, mut hits, mut waits) = (Vec::with_capacity(QUERIES), 0, Vec::with_capacity(QUERIES));
    for query in WORDS {
        if !app.rt.state.session().find.query.text.is_empty() {
            click(&mut app.rt, "find-clear");
        }
        type_text(&mut app.rt, query);
        let start = Instant::now();
        app.rt.key(KeyEvent { key: Key::Enter, mods: Mods::default() });
        let answered = |rt: &Runtime<WindowShell>| {
            let find = &rt.state.session().find;
            find.submitted() == Some(query) && find.pending().is_none() && !find.hits().is_empty()
        };
        let mut ms = timed_frame(&mut app.rt, FRAME_120);
        let deadline = start + crate::test_app::NEVER;
        while !answered(&app.rt) {
            assert!(app.wait(deadline), "no {query:?}'s hits within {:?}", crate::test_app::NEVER);
            ms += timed_frame(&mut app.rt, FRAME_120);
        }
        times.push(ms);
        waits.push(start.elapsed().as_secs_f64() * 1_000.0);
        hits += app.rt.state.session().find.hits().len();
    }
    waits.sort_by(f64::total_cmp);
    Report::new(
        times,
        format!("{hits} hits over {QUERIES} queries; Return to hits p50 {:.0} ms, max {:.0} ms", waits[QUERIES / 2], waits[QUERIES - 1]),
    )
}

/// The search's first match and how many there are, which moves only when a search ran.
fn found(rt: &Runtime<WindowShell>) -> (usize, Option<usize>) {
    let search = rt.state.session().transcript_view().search();
    (search.hits().len(), search.hits().first().map(|h| h.turn))
}

/// ⌘F (which selects the bar's query), `query` typed over it, then frames at 1/120 s until the one that crosses the
/// typing pause and searches; that frame's time.
fn search(rt: &mut Runtime<WindowShell>, query: &str) -> f64 {
    cmd(rt, 'f');
    let before = found(rt);
    type_text(rt, query);
    assert_eq!(rt.state.session().find_bar.query.text, query, "the query replaced the last");
    for _ in 0..MAX_FRAMES {
        let ms = timed_frame(rt, FRAME_120);
        if found(rt) != before {
            settle(rt);
            return ms;
        }
    }
    panic!("{query:?} never searched");
}

fn searches() -> Report<String> {
    let mut app = opened(LONG, WINDOW);
    let times: Vec<f64> = (0..QUERIES).map(|k| search(&mut app.rt, IN_SESSION[k % 2])).collect();
    Report::new(times, format!("{} matches for {:?}", found(&app.rt).0, IN_SESSION[(QUERIES - 1) % 2]))
}

/// 60 ⌘G steps forward through one search's matches, each a timed frame, with the scroll to it settled between.
fn steps() -> Report<String> {
    let mut app = opened(LONG, WINDOW);
    let rt = &mut app.rt;
    search(rt, STEPPED);
    let active = |rt: &Runtime<WindowShell>| rt.state.session().transcript_view().search().active();
    let (mut times, mut moved) = (Vec::with_capacity(STEPS), 0);
    for _ in 0..STEPS {
        let was = active(rt);
        rt.key(KeyEvent { key: Key::Command('g'), mods: CMD });
        times.push(timed_frame(rt, FRAME_120));
        moved += usize::from(active(rt) != was);
        settle(rt);
    }
    assert_eq!(moved, STEPS, "every ⌘G moved the active match");
    Report::new(times, format!("{} matches", found(rt).0))
}

#[test]
#[ignore = "perf: make perf-client"]
fn global_find_answers_under_50ms_p90() {
    let best = best_of("global find", GLOBAL_P90_MS, global);
    assert!(best.at(90) < GLOBAL_P90_MS, "global find: p90 {:.2} ms", best.at(90));
}

#[test]
#[ignore = "perf: make perf-client"]
fn in_session_find_searches_under_50ms_and_steps_under_10ms_p90() {
    let (search, step) = (best_of("in-session search", SEARCH_P90_MS, searches), best_of("in-session ⌘G", STEP_P90_MS, steps));
    assert!(search.at(90) < SEARCH_P90_MS, "in-session search: p90 {:.2} ms", search.at(90));
    assert!(step.at(90) < STEP_P90_MS, "in-session ⌘G: p90 {:.2} ms", step.at(90));
}
