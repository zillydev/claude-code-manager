//! A ```mermaid fence in a reply draws as its diagram, never as its source: settled from the session file, and while
//! the reply streams, from the fence's complete lines until it closes. Either way the diagram lands in the frame that
//! commits it (`rust-ui-motion`).

use ccm_domain::SessionState::{Idle, Running};
use ccm_ui::State;
use rune::Runtime;

use super::opened;
use crate::chat::{HOSTED, enter, show};
use crate::motion::still;
use crate::support::{Replay, Seed, settle, type_text};

/// `shapes/mermaid`: a paragraph, a `flowchart TD` fence of six nodes, a paragraph.
const SETTLED: &str = "shapes/mermaid";
/// The same reply as the CLI streamed it.
const TRACE: &str = "claude-wire/turn-mermaid";
/// The delta after `B -->|No| D[Start claude]`: the fence open, its nodes A to D complete and E still arriving.
const MID_FENCE: &str = "E[Stream the reply\"";
/// Every node label the whole flowchart draws.
const NODES: [&str; 6] = ["Prompt typed", "Session running?", "Queue the message", "Start claude", "Stream the reply", "Session file"];

/// The text drawn inside each flowchart on screen, one list a diagram.
fn flowcharts(rt: &Runtime<State>) -> Vec<Vec<String>> {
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
fn no_source(rt: &Runtime<State>, what: &str) {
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
fn one(rt: &Runtime<State>, what: &str) -> Vec<String> {
    let mut charts = flowcharts(rt);
    assert_eq!(charts.len(), 1, "{what}: one flowchart draws");
    charts.remove(0)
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
