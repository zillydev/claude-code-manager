//! The scroll bars' invariants: every vertical scroll viewport, a growing field's included, sits beside its bar, and no
//! content under a scroll area crosses the strip its bar draws in, shown or hidden at rest.

use super::{Node, TOL, Tree, empty, floats, intersect};

pub fn scroll_bar(tree: &Tree, out: &mut Vec<String>) {
    for (i, n) in tree.nodes.iter().enumerate().filter(|(_, n)| n.live && n.scrolls_y) {
        // A field scrolls its own text; a scroll around one (`auto_grow`) does not, so it needs the bar too.
        if n.field || tree.ancestors(i).any(|a| tree.nodes[a].field) {
            continue;
        }
        let area = tree.parent[i].filter(|&p| tree.nodes[p].key.as_deref() == Some(format!("{}-scroll-area", n.name()).as_str()));
        let bar = area.is_some_and(|p| tree.below(p).any(|d| tree.nodes[d].key.as_deref() == Some("scroll-bar")));
        if !bar {
            out.push(format!(
                "scroll bar: {} scrolls with no scroll bar; build it with parts::scrolling (parts::hard_scrolling around a growing field)",
                n.name()
            ));
        }
    }
}

pub fn bar_clear(tree: &Tree, out: &mut Vec<String>) {
    // A bar hidden at rest still draws there on a scroll or a hover.
    let shown = |n: &&Node| (n.live || n.placed) && n.key.as_deref() == Some("scroll-bar") && !empty(n.rect) && !empty(n.visible);
    for (b, bar) in tree.nodes.iter().enumerate().filter(|(_, n)| shown(n)) {
        let Some(area) = tree.parent[b] else { continue };
        let inside_bar = |d: usize| d == b || tree.ancestors(d).any(|a| a == b);
        for d in tree.below(area).filter(|&d| !inside_bar(d) && tree.content(d) && !floats(&tree.nodes[d])) {
            let cross = intersect(tree.drawn(d, None), bar.rect);
            if cross[2] > TOL && cross[3] > TOL {
                out.push(format!(
                    "bar clear: {} {:?} under {}'s scroll bar {:?}",
                    tree.nodes[d].name(),
                    tree.nodes[d].rect,
                    tree.nodes[area].name(),
                    bar.rect
                ));
            }
        }
    }
}
