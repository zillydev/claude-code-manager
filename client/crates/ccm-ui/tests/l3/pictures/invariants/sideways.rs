//! The transcript's sideways invariants: text cut at a row's edge only inside a sideways scroll, and every such scroll
//! that holds more than it shows drawing its bar at rest.

use super::{BODY, TOL, Tree, deeply_nested, empty, is_transcript_row, right};

/// A transcript row's text laid out past the row's padding but drawn inside it (or not at all) was cut by a clip that
/// does not scroll; one drawn past it is `overflow`'s.
pub(super) fn cut_text(tree: &Tree, out: &mut Vec<String>) {
    for (r, row) in tree.nodes.iter().enumerate().filter(|(_, n)| is_transcript_row(n)) {
        let (left, end) = (row.rect[0] + row.inset[0], right(row.rect) - row.inset[2]);
        let body = tree.below(r).find(|&d| tree.nodes[d].key.as_deref().is_some_and(|k| k.starts_with(BODY)));
        let texts = tree.below(r).filter(|&d| {
            let n = &tree.nodes[d];
            n.live && n.text.is_some() && !n.truncate && !deeply_nested(&n.path)
        });
        for d in texts {
            let ink = tree.nodes[d].ink();
            let past = ink[0] < left - TOL || right(ink) > end + TOL;
            let drawn = tree.drawn(d, Some(body.unwrap_or(r)));
            let scrolled = tree.ancestors(d).take_while(|&a| a != r).any(|a| tree.nodes[a].scrolls_x);
            let inside = empty(drawn) || (drawn[0] >= left - TOL && right(drawn) <= end + TOL);
            if past && inside && !scrolled {
                out.push(format!("cut text: {} {ink:?} cut to {drawn:?} inside {} [{left}, {end}]", tree.nodes[d].name(), row.name()));
            }
        }
    }
}

/// A transcript row's sideways scroll holding content past its edges, with no bar drawn in its scroll area.
pub(super) fn sideways_bar(tree: &Tree, out: &mut Vec<String>) {
    for r in (0..tree.nodes.len()).filter(|&r| is_transcript_row(&tree.nodes[r])) {
        for v in tree.below(r).filter(|&v| tree.nodes[v].live && tree.nodes[v].scrolls_x) {
            let view = tree.nodes[v].rect;
            let wider = tree.below(v).any(|d| {
                let n = &tree.nodes[d];
                n.live && (n.rect[0] < view[0] - TOL || right(n.rect) > right(view) + TOL)
            });
            let area =
                tree.parent[v].filter(|&p| tree.nodes[p].key.as_deref() == Some(format!("{}-scroll-area", tree.nodes[v].name()).as_str()));
            let bar = area.is_some_and(|p| tree.below(p).any(|d| tree.nodes[d].live && tree.nodes[d].key.as_deref() == Some("scroll-bar")));
            if wider && !bar {
                out.push(format!("sideways bar: {} scrolls sideways with no bar drawn at rest", tree.nodes[v].name()));
            }
        }
    }
}
