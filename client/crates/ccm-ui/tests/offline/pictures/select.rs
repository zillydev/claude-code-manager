//! The selection's picture case: one drag from a prompt's bubble through a reply's shell card's command and output and
//! its Markdown into the next prompt, its colour on each surface in both appearances.

use super::{Case, plain};
use crate::support::{TestApp, settle};
use crate::transcript::open;
use crate::transcript_gates::select::{ACROSS, drag_across, ends};

pub const CASES: [Case; 1] = [Case { name: "select-across", seed: plain, setup: select, shows: &["transcript-scroll"], sidebar: false }];

/// Everything open, the drag made, and each surface holding part of the selection.
fn select(app: &mut TestApp, _: (f32, f32)) {
    open(app, ACROSS);
    app.rt.update(|s, _| s.session_mut().set_mode("everything"));
    settle(&mut app.rt);
    // Place the second prompt near the top so the third prompt stays inside the narrow viewport too.
    super::transcript::to_text_at(app, &ends().0, 0.08);
    let rt = &mut app.rt;
    drag_across(rt);
    let selected: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting && e.selected.is_some()).filter_map(|e| e.key).collect();
    for surface in ["text", "script", "result"] {
        assert!(selected.iter().any(|k| k == surface), "no selection on {surface:?}: {selected:?}");
    }
}
