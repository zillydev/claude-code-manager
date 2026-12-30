//! A streamed reply's text block, 8 deltas landing before each of 400 frames at 1/120 s (960 deltas/s), each frame
//! timed: under a short transcript (`inbox/dark`) and at the bottom of the generated 2,000 turns. `ccm-replay` plays
//! `turn-reply` with its last text block's deltas swapped for 3,200 words and a hold before every eighth, so each
//! frame's deltas go out when the test lets that hold go; a last hold before the result keeps the turn open.

use std::cell::Cell;
use std::fmt;
use std::path::Path;
use std::time::Instant;

use ccm_domain::SessionId;
use ccm_domain::backend::chat::BlockKind;
use ccm_domain::machines::host::LiveBlock;
use ccm_ui::WindowShell;
use rune::{Key, Mods, Runtime};
use serde_json::{Value, json};

use crate::scroll::MAX_ROWS_PER_FRAME;
use crate::support::{BEFORE_RESULT, Replay, Seed, TestApp, click, press, settle, type_text};
use crate::timing::{FRAME_120, Report, best_of, timed_frame};
use crate::{LONG, SCROLL, WINDOW, counters, long_seed, opened_in};

const DELTAS_PER_FRAME: usize = 8;
const FRAMES: usize = 400;
/// Frame p90 gates, twice the best p90 measured in the dev profile at load 3–5 (9.55 ms light, 12.73 ms at the
/// bottom of 2,000 turns): every frame rebuilds and lays out the growing block, so it runs past the scroll gate's 8 ms.
const LIGHT_P90_MS: f64 = 20.0;
const WORST_P90_MS: f64 = 26.0;
/// The last delta lands within this many frames of the replay writing it, the timed one included: the fold keeps up
/// with the 960 deltas/s rather than trailing a backlog.
const LAND_FRAMES: usize = 2;
/// The short transcript the light case streams under.
const SHORT: &str = "inbox/dark";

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

fn word(n: usize) -> String {
    format!(" word{n}")
}

fn hold(batch: usize) -> String {
    format!("b{batch}")
}

/// `turn-reply` written to `dir` with its last text block's deltas swapped for the 3,200 words (its message holding
/// them all), and the `Replay` that plays it under a hold before each batch and one before the result.
fn streamed(dir: &Path) -> Replay {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ccm-core/tests/fixtures/claude-wire/turn-reply.jsonl");
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let records: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}"))).collect();
    let out = |r: &Value| r["stdout"].as_str().and_then(|s| serde_json::from_str::<Value>(s).ok());
    let is_text_start = |v: &Value| v["event"]["type"] == "content_block_start" && v["event"]["content_block"]["type"] == "text";
    let Some(start) = records.iter().rposition(|r| out(r).is_some_and(|v| is_text_start(&v))) else { panic!("no text block in {file:?}") };
    let Some(end) = records.iter().skip(start).position(|r| out(r).is_some_and(|v| v["type"] == "assistant")).map(|i| start + i) else {
        panic!("no message after the text block")
    };
    let Some(template) = records[start + 1..end].iter().find_map(out) else { panic!("no delta to copy") };
    let words: Vec<String> = (0..FRAMES * DELTAS_PER_FRAME).map(word).collect();
    let mut lines: Vec<Value> = records[..=start].to_vec();
    for (n, w) in words.iter().enumerate() {
        let mut delta = template.clone();
        delta["event"]["delta"]["text"] = json!(w);
        delta["uuid"] = json!(format!("00000000-0000-4000-8000-{n:012x}"));
        lines.push(json!({ "t": records[start]["t"], "stdout": delta.to_string() }));
    }
    let Some(mut message) = out(&records[end]) else { panic!("unreadable message line") };
    message["message"]["content"][0]["text"] = json!(words.concat());
    lines.push(json!({ "t": records[end]["t"], "stdout": message.to_string() }));
    lines.extend(records[end + 1..].iter().cloned());
    let trace = dir.join("streamed.jsonl");
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(&trace, body).unwrap_or_else(|e| panic!("{}: {e}", trace.display()));
    let play = (0..FRAMES)
        .fold(Replay::new(&path(&trace)), |play, b| play.hold(&hold(b), &format!("\"text\":\"{}\"", word(b * DELTAS_PER_FRAME))));
    play.hold("end", BEFORE_RESULT)
}

fn path(p: &Path) -> String {
    p.display().to_string()
}

/// The block `session`'s turn streams into, once it is its open text block.
fn open_text(rt: &Runtime<WindowShell>, session: &SessionId) -> Option<LiveBlock> {
    let chat = rt.state.shared().chat_now(session)?;
    chat.live.blocks().iter().rfind(|b| !b.done).filter(|b| b.kind == BlockKind::Text).cloned()
}

/// How much text the fold holds for `block` now.
fn folded(rt: &Runtime<WindowShell>, session: &SessionId, block: &LiveBlock) -> usize {
    let chat = rt.state.shared().chat_now(session);
    let found = chat.and_then(|c| c.live.blocks().iter().find(|b| b.message_id == block.message_id && b.index == block.index).cloned());
    found.map_or(0, |b| b.text.len())
}

/// A prompt sent from `name`'s box, its reply held before its first word, then each batch let go before a timed frame
/// and frames until the fold holds every word.
fn stream(app: &mut TestApp, name: &str) -> Report<Streamed> {
    let session = app.sid(name);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Carry on with the next module.");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.hold(&hold(0));
    app.pump_until("the open text block", |rt| open_text(rt, &session).is_some());
    settle(&mut app.rt);
    if name == LONG {
        assert_eq!(app.rt.scroll_at_bottom(SCROLL), Some(true), "the reply streams at the transcript's bottom");
    }
    let Some(block) = open_text(&app.rt, &session) else { panic!("{name} streams no text block") };
    let want = folded(&app.rt, &session, &block) + (0..FRAMES * DELTAS_PER_FRAME).map(|n| word(n).len()).sum::<usize>();
    let (views, rows, _, _) = counters(&app.rt);
    let mut times = Vec::with_capacity(FRAMES);
    let first = Instant::now();
    for b in 0..FRAMES {
        app.release(&hold(b));
        app.hold(&if b + 1 < FRAMES { hold(b + 1) } else { "end".to_owned() });
        times.push(timed_frame(&mut app.rt, FRAME_120));
    }
    let per_s = (FRAMES * DELTAS_PER_FRAME) as f64 / first.elapsed().as_secs_f64();
    let (views2, rows2, _, _) = counters(&app.rt);
    let frames = Cell::new(1);
    if folded(&app.rt, &session, &block) < want {
        app.pump_until("every delta folded", |rt| {
            frames.set(frames.get() + 1);
            folded(rt, &session, &block) >= want
        });
    }
    app.release("end");
    Report::new(times, Streamed { views: views2 - views, rows: rows2 - rows, landed_in: frames.get(), per_s })
}

fn holds(case: &str, gate_ms: f64, best: &Report<Streamed>) {
    let run = &best.detail;
    assert!(best.at(90) < gate_ms, "{case}: p90 {:.2} ms", best.at(90));
    assert!(run.landed_in <= LAND_FRAMES, "{case}: the last delta landed {} frames after it was written", run.landed_in);
    // Each frame's deltas change what the view draws, so it runs once a frame, never more.
    assert!(run.views <= FRAMES as u64, "{case}: {} view runs in {FRAMES} frames", run.views);
    let per_frame = run.rows as f64 / FRAMES as f64;
    assert!(per_frame <= MAX_ROWS_PER_FRAME, "{case}: {per_frame:.2} rows built a frame");
}

/// `seed` with `name` hosted by the streamed trace, opened.
fn measure(seed: Seed, name: &str) -> Report<Streamed> {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let mut app = opened_in(seed.replay(name, streamed(dir.path())), name);
    stream(&mut app, name)
}

fn light() -> Report<Streamed> {
    measure(Seed::new().size(WINDOW), SHORT)
}

fn worst() -> Report<Streamed> {
    measure(long_seed(WINDOW), LONG)
}

#[test]
#[ignore = "perf: make perf-client"]
fn streaming_deltas_land_the_frame_they_arrive_within_the_p90_gates() {
    let light = best_of("stream inbox/dark", LIGHT_P90_MS, light);
    let worst = best_of("stream long session", WORST_P90_MS, worst);
    holds("stream inbox/dark", LIGHT_P90_MS, &light);
    holds("stream long session", WORST_P90_MS, &worst);
}
