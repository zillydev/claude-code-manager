//! Find over `long-session`'s 2,000 turns: global find from Return to its first hits, the in-session search that runs
//! once typing pauses, and ⌘G steps between its matches. The fake answers a global find synchronously on the UI thread
//! from its in-memory turns, so that gate bounds the app's side and the fake's match, never the real store's file scan.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_ui::State;
use rune::{Key, KeyEvent, Mods, Runtime};

use crate::support::{CMD, TALL, click, cmd, runtime_with, settle, type_text};
use crate::timing::{FRAME_120, Report, best_of, timed_frame};
use crate::{LONG, WINDOW, opened};

const QUERIES: usize = 20;
const STEPS: usize = 60;
const GLOBAL_P90_MS: f64 = 50.0;
const SEARCH_P90_MS: f64 = 50.0;
/// Twice the best p90 measured in the dev profile at load 3–5 (13.92 ms): a step rebuilds the 2,000 turns' rows.
const STEP_P90_MS: f64 = 28.0;
/// Frames a query may take to answer before the test gives up on it: the typing pause is 30 of them at 1/120 s.
const MAX_FRAMES: usize = 120;
/// Two queries with different first matches, so each search is told from the last by its hits alone.
const IN_SESSION: [&str; 2] = ["module 12.", "module 3."];

/// Return in the Find tab, then frames until the answer's hits are in, for 20 distinct queries.
fn global() -> Report<String> {
    let Some(backend) = FakeBackend::scenario("long-session").map(Arc::new) else { panic!("no long-session") };
    let mut rt = runtime_with(backend, TALL, true);
    cmd(&mut rt, '3');
    let (mut times, mut hits) = (Vec::with_capacity(QUERIES), 0);
    for k in 0..QUERIES {
        if !rt.state.find.query.text.is_empty() {
            click(&mut rt, "find-clear");
        }
        let query = format!("module {k}");
        type_text(&mut rt, &query);
        rt.key(KeyEvent { key: Key::Enter, mods: Mods::default() });
        let answered = |rt: &Runtime<State>| {
            let find = &rt.state.find;
            find.submitted() == Some(query.as_str()) && find.pending().is_none() && !find.hits().is_empty()
        };
        let mut ms = timed_frame(&mut rt, FRAME_120);
        for frame in 1.. {
            if answered(&rt) {
                break;
            }
            assert!(frame < MAX_FRAMES, "{query:?} never answered: {:?}", rt.state.find.errors());
            ms += timed_frame(&mut rt, FRAME_120);
        }
        times.push(ms);
        hits += rt.state.find.hits().len();
    }
    Report::new(times, format!("{hits} hits over {QUERIES} queries"))
}

/// The search's first match and how many there are, which moves only when a search ran.
fn found(rt: &Runtime<State>) -> (usize, Option<usize>) {
    let search = rt.state.transcript_view().search();
    (search.hits().len(), search.hits().first().map(|h| h.turn))
}

/// ⌘F (which selects the bar's query), `query` typed over it, then frames at 1/120 s until the one that crosses the
/// typing pause and searches; that frame's time.
fn search(rt: &mut Runtime<State>, query: &str) -> f64 {
    cmd(rt, 'f');
    let before = found(rt);
    type_text(rt, query);
    assert_eq!(rt.state.find_bar.query.text, query, "the query replaced the last");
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
    let (_backend, mut rt) = opened("long-session", LONG, WINDOW);
    let times: Vec<f64> = (0..QUERIES).map(|k| search(&mut rt, IN_SESSION[k % 2])).collect();
    Report::new(times, format!("{} matches for {:?}", found(&rt).0, IN_SESSION[(QUERIES - 1) % 2]))
}

/// 60 ⌘G steps forward through one search's matches, each a timed frame, with the scroll to it settled between.
fn steps() -> Report<String> {
    let (_backend, mut rt) = opened("long-session", LONG, WINDOW);
    search(&mut rt, IN_SESSION[0]);
    let active = |rt: &Runtime<State>| rt.state.transcript_view().search().active();
    let (mut times, mut moved) = (Vec::with_capacity(STEPS), 0);
    for _ in 0..STEPS {
        let was = active(&rt);
        rt.key(KeyEvent { key: Key::Command('g'), mods: CMD });
        times.push(timed_frame(&mut rt, FRAME_120));
        moved += usize::from(active(&rt) != was);
        settle(&mut rt);
    }
    assert_eq!(moved, STEPS, "every ⌘G moved the active match");
    Report::new(times, format!("{} matches", found(&rt).0))
}

#[test]
#[ignore = "perf: make perf-client"]
fn global_find_answers_under_50ms_p90() {
    let best = best_of("global find", GLOBAL_P90_MS, global);
    assert!(best.at(90) < GLOBAL_P90_MS, "global find: p90 {:.2} ms", best.at(90));
}

#[test]
#[ignore = "perf: make perf-client"]
fn in_session_find_searches_under_50ms_and_steps_under_28ms_p90() {
    let (search, step) = (best_of("in-session search", SEARCH_P90_MS, searches), best_of("in-session ⌘G", STEP_P90_MS, steps));
    assert!(search.at(90) < SEARCH_P90_MS, "in-session search: p90 {:.2} ms", search.at(90));
    assert!(step.at(90) < STEP_P90_MS, "in-session ⌘G: p90 {:.2} ms", step.at(90));
}
