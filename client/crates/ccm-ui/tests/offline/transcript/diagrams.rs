//! A ```mermaid fence in a reply draws as its diagram, never as its source: settled from the session file, and while
//! the reply streams, from the fence's complete lines until it closes (an open fence with none yet holds an empty
//! place). Either way the diagram lands in the frame that commits it (`rust-ui-motion`).

use ccm_domain::SessionState::{Idle, Running};
use ccm_ui::WindowShell;
use ccm_ui::state::transcript::RowKind;
use ccm_ui::state::transcript::live::LiveRow;
use rune::Runtime;

use super::opened;
use crate::chat::{HOSTED, enter, show};
use crate::motion::still;
use crate::support::{Replay, Seed, settle, type_text};

/// `shapes/mermaid`: a paragraph, a `flowchart TD` fence of six nodes, a paragraph.
const SETTLED: &str = "shapes/mermaid";
/// The same reply as the CLI streamed it, archived for the exact deltas the holds below key on.
const TRACE: &str = "claude-wire/turn-mermaid-boundaries";
/// The same reply as the current CLI streams it, wherever its chunks happen to split.
const CURRENT: &str = "claude-wire/turn-mermaid";
/// The delta after `B -->|No| D[Start claude]`: the fence open, its nodes A to D complete and E still arriving.
const MID_FENCE: &str = "E[Stream the reply\"";
/// The deltas after the fence opens (its `flowchart TD` header next) and after its header (its first node next), and
/// the one after its first edge line `A[Prompt typed] --> B{Session running?}` completes. Each ends on the quote that
/// closes the delta's text, which the prompt the CLI echoes quoting the fence does not hold.
const OPENED: &str = "TD\\n    \"";
const HEADED: &str = "A[Prompt typed\"";
const FIRST_EDGE: &str = "Yes| C[Que\"";
/// Every node label the whole flowchart draws.
const NODES: [&str; 6] = ["Prompt typed", "Session running?", "Queue the message", "Start claude", "Stream the reply", "Session file"];

/// The text drawn inside each flowchart on screen, one list a diagram.
fn flowcharts(rt: &Runtime<WindowShell>) -> Vec<Vec<String>> {
    let all = rt.elements();
    let figures = all.iter().filter(|e| !e.exiting && e.role == "figure" && e.label.as_deref() == Some("Flowchart"));
    figures
        .map(|f| {
            let inside = all.iter().filter(|e| !e.exiting && e.path.starts_with(&f.path));
            inside.filter_map(|e| e.text.clone()).collect()
        })
        .collect()
}

/// Fails if the fence draws as its source (rune-kit's fallback block, keyed `source`, or any text opening on its
/// header) rather than its diagram. The prompt quoting the fence is not the reply drawing it.
fn no_source(rt: &Runtime<WindowShell>, what: &str) {
    let source: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter(|e| e.key.as_deref() == Some("source") || e.text.as_deref().is_some_and(|t| t.trim_start().starts_with("flowchart")))
        .map(|e| e.path)
        .collect();
    assert!(source.is_empty(), "{what}: the fence draws as its source: {source:?}");
}

/// The one flowchart on screen, failing unless there is exactly one.
fn one(rt: &Runtime<WindowShell>, what: &str) -> Vec<String> {
    let mut charts = flowcharts(rt);
    assert_eq!(charts.len(), 1, "{what}: one flowchart draws");
    charts.remove(0)
}

/// The live reply's text so far, whether it draws as a row of its own or continues the last settled one.
fn live_text(rt: &Runtime<WindowShell>) -> String {
    let tv = rt.state.session().transcript_view();
    let rows = tv.live_rows().iter().filter_map(|r| match &r.kind {
        RowKind::Live(LiveRow::Reply { blocks, .. }) => Some(blocks),
        _ => None,
    });
    let continued = tv.rows().iter().filter_map(|r| tv.extension(&r.key)).map(|e| &e.blocks);
    rows.chain(continued).flatten().map(|p| p.text.as_str()).collect()
}

fn draws(chart: &[String], node: &str) -> bool {
    chart.iter().any(|t| t == node)
}

#[test]
fn a_settled_mermaid_fence_draws_its_flowchart_still() {
    let mut app = opened(Seed::new(), SETTLED);
    let rt = &mut app.rt;
    still(rt, "the settled flowchart");
    let chart = one(rt, "settled");
    for node in NODES {
        assert!(draws(&chart, node), "settled: node {node:?} draws: {chart:?}");
    }
    no_source(rt, "settled");
}

#[test]
fn a_streaming_mermaid_fence_draws_its_complete_lines_then_settles_still() {
    let seed = Seed::new().replay(HOSTED, Replay::new(TRACE).hold("fence", MID_FENCE));
    let mut app = seed.start();
    show(&mut app, HOSTED);
    type_text(&mut app.rt, "Draw it.");
    enter(&mut app.rt);
    app.hold("fence");
    app.until_host(HOSTED, Running);
    app.pump_until("the open fence's diagram", |rt| !flowcharts(rt).is_empty());
    settle(&mut app.rt);
    still(&mut app.rt, "the open fence's diagram");
    let open = one(&app.rt, "open fence");
    for node in &NODES[..4] {
        assert!(draws(&open, node), "open fence: complete node {node:?} draws: {open:?}");
    }
    for node in &NODES[4..] {
        assert!(!draws(&open, node), "open fence: {node:?} has not arrived: {open:?}");
    }
    no_source(&app.rt, "open fence");

    app.release("fence");
    app.until_host(HOSTED, Idle);
    app.pump_until("the whole flowchart", |rt| flowcharts(rt).iter().any(|c| draws(c, "Session file")));
    settle(&mut app.rt);
    still(&mut app.rt, "the closed fence's diagram");
    let closed = one(&app.rt, "closed fence");
    for node in NODES {
        assert!(draws(&closed, node), "closed fence: node {node:?} draws: {closed:?}");
    }
    no_source(&app.rt, "closed fence");
}

/// Holds no delta, so a rerecording that splits the reply's chunks elsewhere still has to finish on the whole diagram.
#[test]
fn the_current_claude_trace_finishes_on_its_whole_flowchart() {
    let mut app = Seed::new().replay(HOSTED, Replay::new(CURRENT)).start();
    show(&mut app, HOSTED);
    type_text(&mut app.rt, "Draw it.");
    enter(&mut app.rt);
    app.until_host(HOSTED, Idle);
    app.pump_until("the whole flowchart", |rt| flowcharts(rt).iter().any(|c| NODES.iter().all(|n| draws(c, n))));
    settle(&mut app.rt);
    still(&mut app.rt, "the finished flowchart");
    let chart = one(&app.rt, "current trace");
    for node in NODES {
        assert!(draws(&chart, node), "current trace: node {node:?} draws: {chart:?}");
    }
    no_source(&app.rt, "current trace");
}

#[test]
fn an_open_mermaid_fence_holds_an_empty_place_still_until_its_first_edge_draws() {
    let replay = Replay::new(TRACE).hold("opened", OPENED).hold("headed", HEADED).hold("first edge", FIRST_EDGE);
    let mut app = Seed::new().replay(HOSTED, replay).start();
    show(&mut app, HOSTED);
    type_text(&mut app.rt, "Draw it.");
    enter(&mut app.rt);
    for (hold, tail) in [("opened", "```mermaid"), ("headed", "flowchart TD\n    ")] {
        app.hold(hold);
        app.pump_until(&format!("the reply {hold}"), |rt| live_text(rt).ends_with(tail));
        still(&mut app.rt, hold);
        no_source(&app.rt, hold);
        assert!(flowcharts(&app.rt).is_empty(), "{hold}: no diagram draws before its first edge: {:?}", flowcharts(&app.rt));
        app.release(hold);
    }

    app.hold("first edge");
    app.pump_until("the first edge's diagram", |rt| !flowcharts(rt).is_empty());
    still(&mut app.rt, "the first edge's diagram");
    let chart = one(&app.rt, "first edge");
    for node in &NODES[..2] {
        assert!(draws(&chart, node), "first edge: node {node:?} draws: {chart:?}");
    }
    for node in &NODES[2..] {
        assert!(!draws(&chart, node), "first edge: {node:?} has not arrived: {chart:?}");
    }
    no_source(&app.rt, "first edge");
    app.release("first edge");
    app.until_host(HOSTED, Idle);
}
