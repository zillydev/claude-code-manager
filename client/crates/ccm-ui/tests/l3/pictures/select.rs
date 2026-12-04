//! The selection's picture case: one drag from a prompt's bubble through a reply's Markdown and a shell card's command
//! and output into the next prompt, its colour on each surface in both appearances.

use ccm_core::fake::ScenarioData;
use ccm_ui::State;
use rune::Runtime;

use super::Case;
use crate::support::{settle, sid};
use crate::transcript::{first_idle, open};
use crate::transcript_gates::select::{across_surfaces, drag_across};

pub const CASES: [Case; 1] =
    [Case { name: "select-across", scenario: "idle", data: across, setup: select, shows: &["transcript-scroll"], sidebar: false }];

fn across(d: &mut ScenarioData) {
    if let Some(t) = d.transcripts.get_mut(&sid(first_idle())) {
        t.turns = across_surfaces();
    }
}

/// Everything open, the drag made, and each surface holding part of the selection.
fn select(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, first_idle());
    rt.update(|s, _| s.set_mode("everything"));
    settle(rt);
    drag_across(rt);
    let selected: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting && e.selected.is_some()).filter_map(|e| e.key).collect();
    for surface in ["text", "b0", "script", "result"] {
        assert!(selected.iter().any(|k| k == surface), "no selection on {surface:?}: {selected:?}");
    }
}
