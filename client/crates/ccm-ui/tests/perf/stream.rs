//! A streamed reply's text block fed 8 deltas a frame for 400 frames at 1/120 s (960 deltas/s), each frame timed:
//! under a short transcript (`claude-streaming`'s parked turn) and at the bottom of `long-session`'s 2,000 turns.

use std::fmt;
use std::time::Instant;

use ccm_core::FakeBackend;
use ccm_core::timing::FAKE_SCENARIO_START;
use ccm_domain::SessionId;
use ccm_domain::backend::chat::{BlockKind, ChatEvent};
use ccm_domain::machines::host::LiveBlock;
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use crate::scroll::MAX_ROWS_PER_FRAME;
use crate::support::{click, press, settle, sid, type_text};
use crate::timing::{FRAME_120, Report, best_of, timed_frame};
use crate::{LONG, SCROLL, WINDOW, counters, ns, opened};

const DELTAS_PER_FRAME: usize = 8;
const FRAMES: usize = 400;
/// Frame p90 gates, twice the best p90 measured in the dev profile at load 3–5 (9.55 ms light, 12.73 ms at the
/// bottom of 2,000 turns): every frame rebuilds and lays out the growing block, so it runs past the scroll gate's 8 ms.
const LIGHT_P90_MS: f64 = 20.0;
const WORST_P90_MS: f64 = 26.0;
/// The last delta lands within this many frames of its injection, the timed one included: the fold keeps up with
/// the 960 deltas/s injected rather than trailing a backlog.
const LAND_FRAMES: usize = 2;
/// Untimed frames the drain may take before the test gives up on the deltas ever landing.
const DRAIN_FRAMES: usize = 600;
/// Both scripts' replies think, call a tool and answer: block 2 is the text block.
const TEXT_BLOCK: &str = "stream-2";

struct Streamed {
    views: u64,
    rows: u64,
    landed_in: usize,
    per_s: f64,
}

impl fmt::Display for Streamed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rows = self.rows as f64 / FRAMES as f64;
        write!(
            f,
            "{} views; {rows:.2} rows built per frame; last delta in {} frames; {:.0} deltas/s",
            self.views, self.landed_in, self.per_s
        )
    }
}

/// The block `session`'s turn streams into, which must be its text block.
fn open_text(rt: &Runtime<State>, session: &SessionId) -> LiveBlock {
    let chat = rt.state.shared().chat_now(session);
    let Some(block) = chat.and_then(|c| c.live.blocks().iter().rfind(|b| !b.done).cloned()) else { panic!("{session} streams no block") };
    assert_eq!(block.kind, BlockKind::Text, "{session} is parked in its {:?} block, not its text", block.kind);
    block
}

/// How much text the fold holds for `block` now.
fn folded(rt: &Runtime<State>, session: &SessionId, block: &LiveBlock) -> usize {
    let chat = rt.state.shared().chat_now(session);
    let found = chat.and_then(|c| c.live.blocks().iter().find(|b| b.message_id == block.message_id && b.index == block.index).cloned());
    found.map_or(0, |b| b.text.len())
}

/// Parks `session`'s driver at the text block and lets the window take in what it said.
fn parked(backend: &FakeBackend, rt: &mut Runtime<State>, session: &SessionId) {
    if !backend.hooks().wait_parked(session, TEXT_BLOCK, FAKE_SCENARIO_START) {
        panic!("{session}'s host never parked at {TEXT_BLOCK}");
    }
    settle(rt);
}

/// 8 deltas into `session`'s open text block before each of 400 timed frames, then untimed frames until the fold
/// holds them all.
fn stream(backend: &FakeBackend, rt: &mut Runtime<State>, session: &SessionId) -> Report<Streamed> {
    let block = open_text(rt, session);
    let words: Vec<String> = (0..FRAMES * DELTAS_PER_FRAME).map(|n| format!(" word{n}")).collect();
    let want = folded(rt, session, &block) + words.iter().map(String::len).sum::<usize>();
    let (views, rows, _, _) = counters(rt);
    let mut times = Vec::with_capacity(FRAMES);
    let first = Instant::now();
    for frame in words.chunks(DELTAS_PER_FRAME) {
        for text in frame {
            let delta = ChatEvent::Delta { message_id: block.message_id.clone(), index: block.index, text: text.clone() };
            assert!(backend.hooks().inject_event(session, delta), "{session}'s driver is running");
        }
        times.push(timed_frame(rt, FRAME_120));
    }
    let (views2, rows2, _, _) = counters(rt);
    let mut landed_in = 1;
    while folded(rt, session, &block) < want {
        assert!(landed_in < DRAIN_FRAMES, "{session}: the deltas never all landed");
        rt.frame(0.0);
        landed_in += 1;
    }
    let per_s = words.len() as f64 / first.elapsed().as_secs_f64();
    Report::new(times, Streamed { views: views2 - views, rows: rows2 - rows, landed_in, per_s })
}

fn holds(case: &str, gate_ms: f64, best: &Report<Streamed>) {
    let run = &best.detail;
    assert!(best.at(90) < gate_ms, "{case}: p90 {:.2} ms", best.at(90));
    assert!(run.landed_in <= LAND_FRAMES, "{case}: the last delta landed {} frames after it was injected", run.landed_in);
    // Each frame's deltas change what the view draws, so it runs once a frame, never more.
    assert!(run.views <= FRAMES as u64, "{case}: {} view runs in {FRAMES} frames", run.views);
    let per_frame = run.rows as f64 / FRAMES as f64;
    assert!(per_frame <= MAX_ROWS_PER_FRAME, "{case}: {per_frame:.2} rows built a frame");
}

/// `claude-streaming`'s turn, parked mid its text block at app start.
fn light() -> Report<Streamed> {
    let (backend, mut rt) = opened("claude-streaming", 0x201, WINDOW);
    let session = sid(&ns(0x201));
    parked(&backend, &mut rt, &session);
    stream(&backend, &mut rt, &session)
}

/// A prompt sent from the window's box under `long-session`'s 2,000 turns, its reply parked mid its text block.
fn worst() -> Report<Streamed> {
    let (backend, mut rt) = opened("long-session", LONG, WINDOW);
    let session = sid(&ns(LONG));
    backend.hooks().hold(&session, TEXT_BLOCK);
    click(&mut rt, "composer");
    type_text(&mut rt, "Carry on with the next module.");
    press(&mut rt, Key::Enter, Mods::default());
    parked(&backend, &mut rt, &session);
    assert_eq!(rt.scroll_at_bottom(SCROLL), Some(true), "the reply streams at the transcript's bottom");
    stream(&backend, &mut rt, &session)
}

#[test]
#[ignore = "perf: make perf-client"]
fn streaming_deltas_land_the_frame_they_arrive_within_the_p90_gates() {
    let light = best_of("stream claude-streaming", LIGHT_P90_MS, light);
    let worst = best_of("stream long-session", WORST_P90_MS, worst);
    holds("stream claude-streaming", LIGHT_P90_MS, &light);
    holds("stream long-session", WORST_P90_MS, &worst);
}
