//! Tooltips that add something: a list's option rows carry none (the list's keys line names their keys, and a tooltip
//! would cover the next row), and no tooltip says only the text its element already shows whole.

use super::Tree;

/// An option row with a tooltip.
pub(super) fn quiet_options(tree: &Tree, out: &mut Vec<String>) {
    for n in tree.nodes.iter().filter(|n| n.live && n.role == "option") {
        if let Some(help) = &n.help {
            out.push(format!(
                "tip: {} repeats its list's keys as a tooltip {help:?}; give it .description(...) instead of .help(...)",
                n.name()
            ));
        }
    }
}

/// A tooltip equal to the element's own text, or its texts read in order, while none of them is cut short.
pub(super) fn echoes(tree: &Tree, out: &mut Vec<String>) {
    let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    for (i, n) in tree.nodes.iter().enumerate().filter(|(_, n)| n.live) {
        let Some(help) = n.help.as_deref().map(words) else { continue };
        let shown: Vec<_> =
            std::iter::once(i).chain(tree.below(i)).map(|j| &tree.nodes[j]).filter(|d| d.live && d.text.is_some()).collect();
        let said = words(&shown.iter().filter_map(|d| d.text.as_deref()).collect::<Vec<_>>().join(" "));
        if !shown.is_empty() && !shown.iter().any(|d| d.text_cut) && said == help {
            out.push(format!("tip: {}'s tooltip {help:?} only repeats what it shows; drop the .help(...)", n.name()));
        }
    }
}
