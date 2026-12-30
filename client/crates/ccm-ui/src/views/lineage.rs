//! Lineage in the main pane: the tree overlay and the copy banner above the header. The tree is a card over the window
//! dimmed at half strength: `Session lineage` and its ×, then the family depth-first, each node indented by its depth
//! under the edge that joins it to its parent (`◀ origin`, `⑂ forked at “…”`, `⧉ copied · N shared`) and naming its
//! session with its provider and project; this session's node is marked `● you` and does nothing. A press on the dim,
//! ×, Escape or a node closes it.

use crate::WindowShell;
use ccm_domain::SessionId;
use ccm_domain::lineage::LineageEdge;
use rune::{El, Icon, col, row, text};

use super::parts::{button, dialog, glyph, mono_provider, scrim, scrolling};
use crate::state::State;
use crate::state::lineage::Node;
use crate::tokens::glyphs::FORKED_FROM;
use crate::tokens::transcript::{LINEAGE_MAX_W, LINEAGE_ROOM, lineage_indent};
use crate::tokens::typography::SEMIBOLD;
use crate::tokens::{Theme, Tone, radii, size};

pub(super) fn tree(s: &State, focus: &SessionId, t: &Theme) -> El {
    let p = t.p;
    let close = button(row().key("lineage-close").label("Close").px(t.space.xs).radius(radii::CONTROL).hover_fill(p.hover))
        .on_press(|w: &mut WindowShell| w.session_mut().close_lineage())
        .child(text("×").font(t.font.item).color(p.muted));
    let title = row()
        .w_full()
        .justify_between()
        .center_y()
        .child(text("Session lineage").key("lineage-title").font(t.font.item_strong).color(p.text))
        .child(close);
    let nodes = s.lineage_nodes(focus);
    let list = col().key("lineage-nodes").w_full().children(nodes.iter().map(|n| node(s, n, focus, t)));
    let body = scrolling(col().key("lineage-scroll").w_full().shrink().min_h(size::ZERO).child(list), t);
    let card = dialog("lineage", "dialog", "Session lineage", LINEAGE_MAX_W, |w: &mut WindowShell| w.session_mut().close_lineage(), t)
        .shrink()
        .min_h(size::ZERO)
        .child(title)
        .child(body);
    let room = col().key("lineage-room").w_full().h_frac(LINEAGE_ROOM).center().child(card);
    scrim("lineage-scrim", room, t).fill(p.scrim_dim)
}

fn node(s: &State, n: &Node<'_>, focus: &SessionId, t: &Theme) -> El {
    let p = t.p;
    let id = &n.node.session;
    let current = id == focus;
    let mut line = row()
        .key(format!("node:{id}"))
        .label(n.title.clone())
        .w_full()
        .px(t.space.sm)
        .py(t.space.xs)
        .gap(t.space.xs)
        .center_y()
        .radius(radii::CONTROL);
    if let Some(r) = n.row {
        line = line
            .child(mono_provider(r.provider, Tone::Accent, t))
            .child(text(s.project_name(r)).key("project").font(t.font.control).color(p.accent));
    }
    let name = text(n.title.clone()).key("title").shrink().truncate().min_w(t.min_text_w());
    let line = if current {
        let you = text("● you").key("you").font(t.font.control).color(p.accent).ml(t.space.sm);
        line.fill(p.hover).child(name.font(rune::TextStyle { weight: SEMIBOLD, ..t.font.item }).color(p.accent)).child(you)
    } else {
        let id = id.clone();
        button(line.hover_fill(p.hover))
            .on_press(move |s: &mut WindowShell| s.session_mut().open_node(&id))
            .child(name.font(t.font.item).color(p.text))
    };
    col().key(format!("lineage:{id}")).w_full().pl(lineage_indent(n.node.depth)).child(edge(n, t)).child(line)
}

/// What joins a node to its parent: a fork's branch point opens the parent there.
fn edge(n: &Node<'_>, t: &Theme) -> El {
    let p = t.p;
    let says = match n.node.edge {
        LineageEdge::Root => "◀ origin".to_owned(),
        LineageEdge::Forked => n.snippet.map_or_else(|| "⑂ forked here".to_owned(), |s| format!("⑂ forked at “{s}”")),
        LineageEdge::Copied => match n.row.and_then(|r| r.lineage.copied_overlap) {
            Some(shared) => format!("⧉ copied · {shared} shared"),
            None => "⧉ copied".to_owned(),
        },
    };
    let label = text(says).key("edge").font(t.font.caption).color(p.muted).truncate();
    let joined = (n.snippet.is_some()).then(|| n.node.parent.clone().zip(n.node.branch_message.clone())).flatten();
    let edge = match joined {
        Some((parent, message)) => button(row().key("branch").label("Open the parent session at this point").hover_group())
            .on_press(move |s: &mut WindowShell| s.session_mut().open_branch(&parent, message.clone()))
            .child(label.group_color(p.accent)),
        None => row().child(label),
    };
    edge.pt(t.space.xs + t.space.xxs)
}

/// Above the header of a session copied from another or copied on in others: `⮌ Copied from …` (the ⮌ drawn) and `Also continued
/// as … →`, each opening that session.
pub(super) fn banner(s: &State, t: &Theme) -> Option<El> {
    let r = s.active()?;
    let name = |id: &SessionId| s.data().row(id).map(|row| crate::state::display_name(row, s.data().meta.sessions.get(id.as_str())).0);
    let mut chips = Vec::new();
    if let Some((from, title)) = r.lineage.copied_from.as_ref().and_then(|f| Some((f.clone(), name(f)?))) {
        let says = match r.lineage.copied_overlap {
            Some(n) => format!("Copied from {title} — {n} earlier messages live there"),
            None => format!("Copied from {title}"),
        };
        chips.push(chip("copied-from", Some(&FORKED_FROM), says, "Open the session this one's history was copied from", from, t));
    }
    for (i, copy) in s.rows().iter().filter(|c| c.lineage.copied_from.as_ref() == Some(&r.id)).enumerate() {
        let says = format!("Also continued as {} →", name(&copy.id).unwrap_or_default());
        chips.push(chip(&format!("continued-{i}"), None, says, "Open the session that was copied from this one", copy.id.clone(), t));
    }
    if chips.is_empty() {
        return None;
    }
    let strip = row().key("lineage-banner").w_full().flex_wrap().px(t.space.lg).py(t.space.xs + t.space.xxs).gap(t.space.sm).center_y();
    Some(strip.fill(t.p.surface).children(chips))
}

/// A banner chip: its glyph (drawn, as the fonts lack ⮌) before what it says.
fn chip(key: &str, mark: Option<&'static Icon>, says: String, help: &str, to: SessionId, t: &Theme) -> El {
    let p = t.p;
    let frame = row().key(key).label(help).help(help).px(t.space.sm).py(t.space.xxs).gap(t.space.xs).center_y();
    button(frame.radius(radii::CONTROL).border(size::BORDER, p.border).hover_group())
        .hover_border(p.accent)
        .on_press(move |s: &mut WindowShell| s.session_mut().select(&to))
        .children(mark.map(|m| glyph(m, size::META_ICON).color(p.muted).group_color(p.accent)))
        .child(text(says).font(t.font.control).color(p.muted).group_color(p.accent).truncate())
}
