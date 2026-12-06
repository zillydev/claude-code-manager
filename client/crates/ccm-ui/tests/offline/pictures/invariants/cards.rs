//! The tool cards' invariants: every card lies whole inside its transcript row (top to bottom, as `overflow` holds it
//! side to side), and every diff box has a definite, non-zero height that its diff view fills (a diff view in an
//! auto-height box lays out 0 tall) from past the box's left rule; its rows fit it unless the mode caps it (a clamp's
//! fade, the scroll box); and a clamp's fade ends with the body it fades, never over the room below it, and starts
//! past a ruled box's left rule.

use ccm_domain::appearance::SCROLL_PX;
use ccm_ui::tokens::transcript::{RULE_W, scroll_box};

use super::{TOL, Tree, bottom, is_transcript_row};

/// A card (`card`) or a card's open parts (`parts`) reaching above or below the row holding it.
pub(super) fn cards_in_rows(tree: &Tree, out: &mut Vec<String>) {
    let cards = tree.nodes.iter().enumerate().filter(|(_, n)| n.live && matches!(n.key.as_deref(), Some("card" | "parts")));
    for (i, card) in cards {
        let Some(row) = tree.ancestors(i).map(|a| &tree.nodes[a]).find(|n| is_transcript_row(n)) else { continue };
        if card.rect[1] < row.rect[1] - TOL || bottom(card.rect) > bottom(row.rect) + TOL {
            out.push(format!("card in row: {} {:?} reaches past {} {:?}", card.path, card.rect, row.name(), row.rect));
        }
    }
}

/// A diff's box (`diff:…-box`, `changes:…-box`) with no height, a diff view not filling it or covering its rule, or rows
/// taller than an uncapped box (the view would hide its last lines in a box the mode means to hold them all).
pub(super) fn diff_boxes(tree: &Tree, out: &mut Vec<String>) {
    let boxes = tree.nodes.iter().enumerate().filter(|(_, n)| {
        n.live && n.key.as_deref().is_some_and(|k| (k.starts_with("diff:") || k.starts_with("changes:")) && k.ends_with("-box"))
    });
    for (b, frame) in boxes {
        let Some(key) = frame.key.as_deref().and_then(|k| k.strip_suffix("-box")) else { continue };
        if frame.rect[3] <= TOL {
            out.push(format!("diff box: {key} is {:?}", frame.rect));
        }
        let view = tree.below(b).map(|d| &tree.nodes[d]).find(|n| n.key.as_deref() == Some(key));
        match view {
            Some(v) if (v.rect[3] - frame.rect[3]).abs() > TOL => {
                out.push(format!("diff box: {key}'s view is {:?} in a box {:?}", v.rect, frame.rect))
            }
            Some(v) if v.rect[0] < frame.rect[0] + RULE_W - TOL => {
                out.push(format!("diff box: {key}'s view at x {} paints over the box's left rule (box x {})", v.rect[0], frame.rect[0]))
            }
            None => out.push(format!("diff box: {key} holds no diff view")),
            Some(_) => {}
        }
        let below = || tree.below(b).map(|d| &tree.nodes[d]);
        let capped = below().any(|n| n.key.as_deref() == Some("fade")) || frame.rect[3] >= scroll_box(SCROLL_PX.diffs) - TOL;
        let rows = below().find(|n| n.key.as_deref() == Some("rows") && n.path.contains(&format!("/{key}/")));
        if let Some(rows) = rows.filter(|r| !capped && r.rect[3] > frame.rect[3] + TOL) {
            out.push(format!("diff box: {key}'s rows are {} tall in a box {:?}", rows.rect[3], frame.rect));
        }
    }
}

/// A clamp's `fade` reaching below the body it is pinned over (its siblings): it would paint the body's fill over
/// whatever lies under the body's box; or starting left of a card part's rule (`input-box`, `output-box`), over it.
pub(super) fn fades(tree: &Tree, out: &mut Vec<String>) {
    for (i, fade) in tree.nodes.iter().enumerate().filter(|(_, n)| n.live && n.key.as_deref() == Some("fade")) {
        let Some(up) = tree.parent[i] else { continue };
        let siblings = || (0..tree.nodes.len()).filter(|&j| j != i && tree.parent[j] == Some(up)).map(|j| &tree.nodes[j]);
        let Some(end) = siblings().map(|n| bottom(n.rect)).reduce(f32::max) else { continue };
        if bottom(fade.rect) > end + TOL {
            out.push(format!("fade: {} ends at {} past its body's {end}", fade.path, bottom(fade.rect)));
        }
        let ruled = siblings().find(|n| matches!(n.key.as_deref(), Some("input-box" | "output-box")));
        if let Some(b) = ruled.filter(|b| fade.rect[0] < b.rect[0] + RULE_W - TOL) {
            out.push(format!("fade: {} at x {} paints over its box's left rule (box x {})", fade.path, fade.rect[0], b.rect[0]));
        }
    }
}
