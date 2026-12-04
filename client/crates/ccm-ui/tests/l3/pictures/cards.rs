//! The tool cards' picture cases: the `cards` scenario's Claude and Agy sessions in Everything (every card open in
//! full) and in Default (each card its header, an answered question its bubble), stopped at each prompt and then at
//! cards further down so that, at each window size and in each of the two modes, every card is whole in some picture;
//! both sessions in Default with cards opened by a press; the renderer torture's ten-thousand-line result and huge
//! diff clamped in Truncated; a prompt's image in the lightbox; and a reply's screenshots by path. The matrix gathers
//! what its dark pictures show of each card and fails naming any card no picture of a mode shows whole.

use std::collections::HashMap;

use ccm_ui::State;
use ccm_ui::state::transcript::RowKind;
use rune::Runtime;

use super::Case;
use super::transcript::{open, plain, to_text, up};
use crate::support::{rect, settle};

/// Session `n` in Everything (or `mode`), wheeled until prompt `needle` sits a quarter down the view, then on `down`
/// views (each stop 0.7 of a view past the last, so neighbouring pictures overlap).
macro_rules! stop {
    ($name:literal, $n:expr, $needle:literal) => {
        stop!($name, $n, $needle, 0.0)
    };
    ($name:literal, $n:expr, $needle:literal, $down:expr) => {
        stop!($name, $n, $needle, $down, "everything")
    };
    ($name:literal, $n:expr, $needle:literal, $down:expr, $mode:literal) => {
        Case {
            name: $name,
            scenario: "cards",
            data: plain,
            setup: |rt, _| {
                at(rt, $n, $mode, $needle);
                if $down > 0.0 {
                    up(rt, -rect(rt, "transcript-scroll")[3] * $down);
                }
            },
            shows: &["transcript-scroll"],
            sidebar: false,
        }
    };
}

pub static EVERYTHING: [Case; 40] = [
    stop!("cards-claude-edits", CLAUDE, "Fix the key."),
    stop!("cards-claude-edits-2", CLAUDE, "Fix the key.", 0.7),
    // Half stops where the dock under the transcript leaves a card between two whole ones at the narrow size.
    stop!("cards-claude-edits-half", CLAUDE, "Fix the key.", 0.35),
    stop!("cards-claude-edits-half-2", CLAUDE, "Fix the key.", 1.05),
    stop!("cards-claude-shell", CLAUDE, "Run the tests."),
    stop!("cards-claude-shell-2", CLAUDE, "Run the tests.", 0.7),
    stop!("cards-claude-shell-3", CLAUDE, "Run the tests.", 1.05),
    stop!("cards-claude-reads", CLAUDE, "Look around."),
    stop!("cards-claude-reads-2", CLAUDE, "Look around.", 0.7),
    stop!("cards-claude-reads-3", CLAUDE, "Look around.", 1.4),
    stop!("cards-claude-reads-4", CLAUDE, "Look around.", 2.1),
    stop!("cards-claude-tasks", CLAUDE, "Plan the port."),
    stop!("cards-claude-tasks-2", CLAUDE, "Plan the port.", 0.7),
    stop!("cards-claude-tasks-3", CLAUDE, "Plan the port.", 1.4),
    stop!("cards-claude-tasks-4", CLAUDE, "Plan the port.", 2.1),
    stop!("cards-claude-tasks-5", CLAUDE, "Plan the port.", 2.8),
    stop!("cards-claude-agents", CLAUDE, "Get help."),
    stop!("cards-claude-agents-2", CLAUDE, "Get help.", 0.7),
    stop!("cards-claude-agents-3", CLAUDE, "Get help.", 1.4),
    stop!("cards-claude-agents-4", CLAUDE, "Get help.", 2.1),
    stop!("cards-claude-questions", CLAUDE, "Ask me what you need."),
    stop!("cards-claude-questions-2", CLAUDE, "Ask me what you need.", 0.7),
    stop!("cards-claude-questions-3", CLAUDE, "Ask me what you need.", 1.4),
    stop!("cards-agy-edits", AGY, "Make the edits."),
    stop!("cards-agy-edits-2", AGY, "Make the edits.", 0.7),
    stop!("cards-agy-edits-3", AGY, "Make the edits.", 1.4),
    stop!("cards-agy-run", AGY, "Build and look around."),
    stop!("cards-agy-run-2", AGY, "Build and look around.", 0.7),
    stop!("cards-agy-run-3", AGY, "Build and look around.", 1.4),
    stop!("cards-agy-run-4", AGY, "Build and look around.", 2.1),
    stop!("cards-agy-agents", AGY, "Split the work."),
    stop!("cards-agy-agents-2", AGY, "Split the work.", 0.7),
    stop!("cards-agy-agents-3", AGY, "Split the work.", 1.4),
    stop!("cards-agy-agents-4", AGY, "Split the work.", 2.1),
    stop!("cards-agy-agents-half", AGY, "Split the work.", 2.45),
    stop!("cards-agy-agents-5", AGY, "Split the work.", 2.8),
    stop!("cards-agy-questions", AGY, "Ask me first."),
    stop!("cards-agy-questions-2", AGY, "Ask me first.", 0.7),
    // The notes after the exchanges: a subagent's, teammates' in each colour and a session's.
    stop!("cards-claude-peers", CLAUDE, "Waiting for the next task."),
    stop!("cards-claude-peers-2", CLAUDE, "Waiting for the next task.", 0.7),
];

pub static DEFAULT: [Case; 13] = [
    stop!("cards-claude-default-edits", CLAUDE, "Fix the key.", 0.0, "default"),
    stop!("cards-claude-default-shell", CLAUDE, "Run the tests.", 0.0, "default"),
    stop!("cards-claude-default-reads", CLAUDE, "Look around.", 0.0, "default"),
    stop!("cards-claude-default-tasks", CLAUDE, "Plan the port.", 0.0, "default"),
    stop!("cards-claude-default-agents", CLAUDE, "Get help.", 0.0, "default"),
    stop!("cards-claude-default-questions", CLAUDE, "Ask me what you need.", 0.0, "default"),
    stop!("cards-claude-default-questions-2", CLAUDE, "Ask me what you need.", 0.7, "default"),
    stop!("cards-claude-default-questions-3", CLAUDE, "Ask me what you need.", 1.4, "default"),
    stop!("cards-agy-default-edits", AGY, "Make the edits.", 0.0, "default"),
    stop!("cards-agy-default-run", AGY, "Build and look around.", 0.0, "default"),
    stop!("cards-agy-default-agents", AGY, "Split the work.", 0.0, "default"),
    stop!("cards-agy-default-questions", AGY, "Ask me first.", 0.0, "default"),
    stop!("cards-agy-default-questions-half", AGY, "Ask me first.", 0.35, "default"),
];

pub const CASES: [Case; 6] = [
    Case {
        name: "cards-claude-opened",
        scenario: "cards",
        data: plain,
        setup: claude_opened,
        shows: &["transcript-scroll"],
        sidebar: false,
    },
    Case { name: "cards-agy-opened", scenario: "cards", data: plain, setup: agy_opened, shows: &["transcript-scroll"], sidebar: false },
    Case { name: "cards-truncated", scenario: "torture-formatting", data: plain, setup: truncated, shows: &["clamp"], sidebar: false },
    Case {
        name: "cards-truncated-diff",
        scenario: "torture-formatting",
        data: plain,
        setup: truncated_diff,
        shows: &["clamp"],
        sidebar: false,
    },
    Case { name: "cards-lightbox", scenario: "cards", data: plain, setup: lightbox, shows: &["lightbox-image"], sidebar: false },
    Case { name: "cards-claude-shots", scenario: "cards", data: plain, setup: shots, shows: &["path-chip", "code-images"], sidebar: false },
];

const CLAUDE: u32 = 0xe01;
const AGY: u32 = 0xe02;
const TORTURE: u32 = 0xb01;

/// Session `n` open in mode `mode`, its images decoded, wheeled back to `prompt`.
fn at(rt: &mut Runtime<State>, n: u32, mode: &str, prompt: &str) {
    open(rt, n);
    rt.update(|s, _| s.set_mode(mode));
    rt.state.transcript_view().images.wait();
    settle(rt);
    to_text(rt, prompt);
}

/// Default mode, the ANSI test run's card and the file-changing one opened from their headers.
fn claude_opened(rt: &mut Runtime<State>, _: (f32, f32)) {
    at(rt, CLAUDE, "default", "Run the tests.");
    press_labelled(rt, "Show the Bash call");
    press_labelled(rt, "Show the Bash call");
}

/// Default mode, the build's shell card opened from its header.
fn agy_opened(rt: &mut Runtime<State>, _: (f32, f32)) {
    at(rt, AGY, "default", "Build and look around.");
    press_labelled(rt, "Show the run_command call");
}

fn truncated(rt: &mut Runtime<State>, _: (f32, f32)) {
    at(rt, TORTURE, "truncated", "Print ten thousand lines.");
}

fn truncated_diff(rt: &mut Runtime<State>, _: (f32, f32)) {
    at(rt, TORTURE, "truncated", "Offset every value.");
}

/// The screenshot under the first prompt, pressed.
fn lightbox(rt: &mut Runtime<State>, _: (f32, f32)) {
    at(rt, CLAUDE, "default", "Here is the screenshot.");
    press_labelled(rt, "Image 1, click to view");
}

/// The reply naming its screenshots: the read one drawn, the missing one's path, the code path's thumbnail.
fn shots(rt: &mut Runtime<State>, _: (f32, f32)) {
    at(rt, CLAUDE, "default", "Show me the screenshots.");
    rt.state.transcript_view().images.wait();
    settle(rt);
    settle(rt);
}

/// Presses the first element in view whose label is `label`, as a reader clicks the first such control they see.
pub fn press_labelled(rt: &mut Runtime<State>, label: &str) {
    let found = rt.elements().into_iter().find(|e| !e.exiting && e.visible[3] > 0.0 && e.label.as_deref() == Some(label));
    let Some(e) = found else { panic!("nothing labelled {label:?} in view") };
    let (x, y) = (e.visible[0] + e.visible[2] / 2.0, e.visible[1] + e.visible[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(rt.double_click_interval + 0.01);
    settle(rt);
}

/// Each card's spans in view, in its own coordinates, gathered across a mode's cases at one size: `(its height, its
/// name, spans)` by card.
pub type Seen = HashMap<String, (f32, String, Vec<(f32, f32)>)>;

/// The mode whose coverage `case` counts towards: one of the stops above.
pub fn coverage(case: &Case) -> Option<&'static str> {
    let of = |list: &[Case]| list.iter().any(|c| std::ptr::eq(c, case));
    if of(&EVERYTHING) {
        Some("Everything")
    } else if of(&DEFAULT) {
        Some("Default")
    } else {
        None
    }
}

/// Adds what `rt` shows of each card its open session draws.
pub fn gather(rt: &Runtime<State>, seen: &mut Seen) {
    let all: Vec<rune::ElementInfo> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
    for row in rt.state.transcript_view().rows() {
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
