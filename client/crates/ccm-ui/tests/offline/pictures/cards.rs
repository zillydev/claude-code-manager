//! The tool cards' picture cases: the captured card sessions in Everything (every card open in full) and in Default
//! (each card its header), stopped at their first prompt and then further down so that, at each window size and in
//! each of the two modes, every card is whole in some picture; two sessions in Default with cards opened by a press;
//! and the torture session's three-thousand-line output clamped in Truncated. The matrix gathers what its dark
//! pictures show of each card and fails naming any card no picture of a mode shows whole.

use std::collections::HashMap;

use ccm_ui::WindowShell;
use ccm_ui::state::transcript::RowKind;
use rune::Runtime;

use super::transcript::{AGY, CLAUDE, TORTURE, open, to_text, up};
use super::{Case, plain};
use crate::support::{TestApp, press_labelled, press_last_labelled, rect, settle};

/// Fixture `$name` in Everything (or `$mode`), wheeled until its first prompt sits a quarter down the view, then on
/// `$down` views (each stop 0.7 of a view past the last, so neighbouring pictures overlap).
macro_rules! stop {
    ($case:literal, $name:expr, $prompt:literal, $down:expr) => {
        stop!($case, $name, $prompt, $down, "everything")
    };
    ($case:literal, $name:expr, $prompt:literal, $down:expr, $mode:literal) => {
        Case {
            name: $case,
            seed: plain,
            setup: |app, _| {
                at(app, $name, $mode, $prompt);
                if $down > 0.0 {
                    let h = rect(&app.rt, "transcript-scroll")[3];
                    up(app, -h * $down);
                }
            },
            shows: &["transcript-scroll"],
            sidebar: false,
        }
    };
}

const EDITS: &str = "claude-edit-diff";
const AGENTS: &str = "claude-subagent-badges";

pub static EVERYTHING_CLAUDE: [Case; 14] = [
    stop!("cards-claude-tools", CLAUDE, "Do these in order", 0.0),
    stop!("cards-claude-tools-2", CLAUDE, "Do these in order", 0.7),
    stop!("cards-claude-tools-3", CLAUDE, "Do these in order", 1.4),
    stop!("cards-claude-tools-4", CLAUDE, "Do these in order", 2.1),
    stop!("cards-claude-tools-5", CLAUDE, "Do these in order", 2.8),
    stop!("cards-claude-tools-6", CLAUDE, "Do these in order", 3.5),
    stop!("cards-claude-tools-half", CLAUDE, "Do these in order", 0.35),
    stop!("cards-claude-tools-half-2", CLAUDE, "Do these in order", 1.05),
    stop!("cards-claude-tools-half-3", CLAUDE, "Do these in order", 1.75),
    stop!("cards-claude-edits", EDITS, "Read calc.py", 0.0),
    stop!("cards-claude-edits-2", EDITS, "Read calc.py", 0.7),
    stop!("cards-claude-edits-3", EDITS, "Read calc.py", 1.4),
    stop!("cards-claude-agents", AGENTS, "Use the Agent tool", 0.0),
    stop!("cards-claude-agents-2", AGENTS, "Use the Agent tool", 0.7),
];

pub static EVERYTHING_AGY: [Case; 10] = [
    stop!("cards-agy-tools", AGY, "Use your tools", 0.0),
    stop!("cards-agy-tools-2", AGY, "Use your tools", 0.7),
    stop!("cards-agy-tools-3", AGY, "Use your tools", 1.4),
    stop!("cards-agy-tools-4", AGY, "Use your tools", 2.1),
    stop!("cards-agy-tools-half", AGY, "Use your tools", 0.35),
    stop!("cards-agy-tools-half-2", AGY, "Use your tools", 1.05),
    stop!("cards-agy-tools-half-3", AGY, "Use your tools", 1.75),
    stop!("cards-agy-tools-5", AGY, "Use your tools", 2.8),
    stop!("cards-agy-tools-half-4", AGY, "Use your tools", 2.45),
    stop!("cards-agy-tools-6", AGY, "Use your tools", 3.5),
];

pub static DEFAULT: [Case; 6] = [
    stop!("cards-claude-default-tools", CLAUDE, "Do these in order", 0.0, "default"),
    stop!("cards-claude-default-tools-2", CLAUDE, "Do these in order", 0.7, "default"),
    stop!("cards-claude-default-edits", EDITS, "Read calc.py", 0.0, "default"),
    stop!("cards-claude-default-agents", AGENTS, "Use the Agent tool", 0.0, "default"),
    stop!("cards-agy-default-tools", AGY, "Use your tools", 0.0, "default"),
    stop!("cards-agy-default-tools-2", AGY, "Use your tools", 0.7, "default"),
];

pub const CASES: [Case; 3] = [
    Case { name: "cards-claude-opened", seed: plain, setup: claude_opened, shows: &["transcript-scroll"], sidebar: false },
    Case { name: "cards-agy-opened", seed: plain, setup: agy_opened, shows: &["transcript-scroll"], sidebar: false },
    Case { name: "cards-truncated", seed: plain, setup: truncated, shows: &["clamp"], sidebar: false },
];

/// Fixture `name` open in mode `mode`, its images decoded, wheeled back to `prompt`.
fn at(app: &mut TestApp, name: &str, mode: &str, prompt: &str) {
    open(app, name);
    app.rt.update(|s, _| s.session_mut().set_mode(mode));
    app.rt.state.session().transcript_view().images.wait();
    settle(&mut app.rt);
    to_text(app, prompt);
}

/// Default mode, two of the reply's Bash cards opened from their headers.
fn claude_opened(app: &mut TestApp, _: (f32, f32)) {
    at(app, CLAUDE, "default", "Do these in order");
    press_last_labelled(&mut app.rt, "Show the Bash call");
    press_last_labelled(&mut app.rt, "Show the Bash call");
}

/// Default mode, a shell card opened from its header.
fn agy_opened(app: &mut TestApp, _: (f32, f32)) {
    at(app, AGY, "default", "Use your tools");
    press_labelled(&mut app.rt, "Show the run_command call");
}

fn truncated(app: &mut TestApp, _: (f32, f32)) {
    at(app, TORTURE, "truncated", "Run these two Bash commands");
}

/// Each card's spans in view, in its own coordinates, gathered across a mode's cases at one size: `(its height, its
/// name, spans)` by card.
pub type Seen = HashMap<String, (f32, String, Vec<(f32, f32)>)>;

/// The mode whose coverage `case` counts towards: one of the stops above.
pub fn coverage(case: &Case) -> Option<&'static str> {
    let of = |list: &[Case]| list.iter().any(|c| std::ptr::eq(c, case));
    if of(&EVERYTHING_CLAUDE) || of(&EVERYTHING_AGY) {
        Some("Everything")
    } else if of(&DEFAULT) {
        Some("Default")
    } else {
        None
    }
}

/// Adds what `rt` shows of each card its open session draws.
pub fn gather(rt: &Runtime<WindowShell>, seen: &mut Seen) {
    let all: Vec<rune::ElementInfo> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
    for row in rt.state.session().transcript_view().rows() {
        let RowKind::Turn(tr) = &row.kind else { continue };
        for (b, card) in &tr.cards {
            let id = format!("{}/b{b}", row.key);
            let under = format!("/{}/ring/", row.key);
            let ends = [format!("/blocks/b{b}/card"), format!("/blocks/b{b}/ask-answer")];
            let Some(e) = all.iter().find(|e| e.path.contains(&under) && ends.iter().any(|end| e.path.ends_with(end.as_str()))) else {
                continue;
            };
            let entry = seen.entry(id).or_insert_with(|| (0.0, card.name.clone(), Vec::new()));
            entry.0 = e.rect[3];
            if e.visible[3] > 0.0 {
                entry.2.push((e.visible[1] - e.rect[1], e.visible[1] + e.visible[3] - e.rect[1]));
            }
        }
    }
}

/// Every card `seen` holds that no picture showed whole, named for a failure.
pub fn unseen(what: &str, seen: &Seen) -> Vec<String> {
    let mut out: Vec<String> = seen
        .iter()
        .filter(|(_, (h, _, spans))| !covers(*h, spans))
        .map(|(id, (h, name, spans))| format!("{what}: no picture shows all of {name} ({id}, {h} tall): {spans:?}"))
        .collect();
    out.sort();
    out
}

/// Whether `spans` cover `0..h` (to half a point).
fn covers(h: f32, spans: &[(f32, f32)]) -> bool {
    let mut spans = spans.to_vec();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut reach = 0.0_f32;
    for (from, to) in spans.iter() {
        if *from > reach + 0.5 {
            return false;
        }
        reach = reach.max(*to);
    }
    h > 0.0 && reach >= h - 0.5
}
