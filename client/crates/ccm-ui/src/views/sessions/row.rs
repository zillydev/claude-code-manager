//! A session's row as the Tauri app's `SessionRow` draws it, over a hairline: the status dot in its gutter (a check
//! while picked), the provider's mark and the project in the accent, and how long since its last turn; the name
//! (alias, then title, then latest prompt; semibold while unread) and the latest prompt beneath when it differs; then
//! the context size, the fork count, where it was forked or copied from, the note mark and tag chips. The open row is
//! tinted with the accent and edged in it on the left, a picked one tinted more faintly. Names and prompts lay out in
//! their own direction, so a Hebrew or Arabic title never mirrors the row around it. A right-click or the ⋯ a hover
//! reveals opens the session's actions.

use ccm_domain::SessionRow;
use ccm_domain::lineage::parent_of;
use rune::{El, col, el, row, text};

use super::super::parts::{button, chip, dot, giving_way, glyph, hairline, mono_provider, name_text};
use crate::list::filter::last_turn_ms;
use crate::list::time::ago;
use crate::state::row_menu::more_key;
use crate::state::{MenuAnchor, State, display_name, row_tokens_label, status};
use crate::tokens::glyphs::{CIRCLE_CHECK, FORK, FORKED_FROM, MORE, NOTE, Status};
use crate::tokens::layout::points;
use crate::tokens::{Theme, Tone, opacity, radii, size};

pub(super) fn row_key(r: &SessionRow) -> String {
    format!("session:{}", r.id)
}

pub(super) fn session_row(s: &State, r: &SessionRow, t: &Theme) -> El {
    let (name, prompt) = display_name(r, s.data().meta.sessions.get(r.id.as_str()));
    let (open, picked) = (s.active_id() == Some(&r.id), s.is_picked(&r.id));
    let status = status(r, s.activity(&r.id), s.data().unread(r));
    let font = if status == Status::Unread { t.font.item_strong } else { t.font.item };
    let body = col().w_full().child(row().w_full().child(name_text(name.clone(), "title", font).color(t.p.text)));
    let body = match prompt {
        Some(prompt) => body.child(prompt_line(prompt, t)),
        None => body,
    };
    let lines = col()
        .grow(size::FILL)
        .min_w(size::ZERO)
        .py(t.space.sm)
        .pr(t.space.sm)
        .gap(t.space.xxs)
        .child(head(s, r, status, picked, t))
        .child(body.child(facts(s, r, t)).pl(size::ROW_GUTTER));
    let rail = el().w(size::ROW_RAIL).self_stretch();
    let content = row().w_full().child(if open { rail.fill(t.p.accent) } else { rail }).child(lines).child(more(s, r, t));
    let (id, menu_id) = (r.id.clone(), r.id.clone());
    let row_el = button(col().key(row_key(r)).label(name).w_full())
        .role("option")
        .hover_group()
        .checked(open || picked)
        .on_press_tx(move |s: &mut State, tx| s.press_row(&id, tx.mods()))
        .on_secondary_press(move |s: &mut State, at, _tx| s.open_row_menu(menu_id.clone(), MenuAnchor::Point(at)))
        .child(content)
        .child(hairline(t));
    // The tint stays under the pointer, as the Tauri app's inline fill wins over its hover.
    match (open, picked) {
        (true, _) => row_el.fill(t.p.selection),
        (false, true) => row_el.fill(t.p.picked),
        (false, false) => row_el.hover_fill(t.p.hover),
    }
}

/// The status gutter, the provider's mark and the project in the accent, and the time since the last turn.
fn head(s: &State, r: &SessionRow, status: Status, picked: bool, t: &Theme) -> El {
    let gutter = if picked {
        glyph(&CIRCLE_CHECK, size::META_ICON).color(t.p.accent).key("picked").label("picked")
    } else {
        dot(status, size::ROW_DOT, t)
    };
    let project = giving_way(text(r.project.clone()), &r.project, t).key("project").font(t.font.control_strong).color(t.p.accent);
    row()
        .w_full()
        .center_y()
        .child(row().w(size::ROW_GUTTER).justify_center().child(gutter))
        .child(row().shrink().min_w(size::ZERO).gap(t.space.xs).center_y().child(mono_provider(r.provider, Tone::Accent, t)).child(project))
        .child(el().grow(size::FILL).min_w(t.space.sm))
        .child(text(ago(s.shared().now_ms(), last_turn_ms(r))).key("updated").font(t.font.caption).color(t.p.muted))
}

fn prompt_line(prompt: String, t: &Theme) -> El {
    let marker = text("›").font(t.font.detail).color(t.p.muted);
    row()
        .key("prompt-line")
        .w_full()
        .gap(t.space.xxs)
        .center_y()
        .child(marker)
        .child(name_text(prompt, "prompt", t.font.detail).color(t.p.muted))
}

/// The ⋯ that opens the row's actions, shown while the row is hovered or holds focus, and while its menu is open.
fn more(s: &State, r: &SessionRow, t: &Theme) -> El {
    let id = r.id.clone();
    let open = s.row_menu().is_some_and(|m| m.session == r.id && m.anchor == MenuAnchor::More);
    let more = button(row().key(more_key(&r.id)).label("Session actions").size(size::MORE, size::MORE).center().radius(radii::CONTROL))
        .hover_fill(t.p.hover)
        .on_press(move |s: &mut State| s.open_row_menu(id.clone(), MenuAnchor::More))
        .child(glyph(&MORE, size::MORE_ICON).color(t.p.muted));
    let more = if open { more } else { more.group_opacity(opacity::HIDDEN, opacity::SHOWN) };
    col().self_stretch().center().pr(t.space.xs).child(more)
}

/// The row's last line: context size, fork count, where it came from, the note mark and tags. Where it came from and
/// long tags give way, so a long parent name never pushes the rest past the row; as many chips show as the sidebar's
/// width leaves room for (`Theme::row_tags`), the rest counted in "+N".
fn facts(s: &State, r: &SessionRow, t: &Theme) -> El {
    let data = s.data();
    let tokens = text(row_tokens_label(r.total_tokens)).key("tokens").font(t.font.caption).color(t.p.muted);
    let mut facts = row().w_full().pt(t.space.xxs).gap(t.space.sm).center_y().child(tokens);
    let forks = s.children_of(&r.id);
    if forks > 0 {
        let label = if forks == 1 { "1 fork or copy".to_owned() } else { format!("{forks} forks or copies") };
        let count = text(forks.to_string()).key("forks").label(label).font(t.font.caption).color(t.p.accent_soft);
        facts = facts.child(lineage(glyph(&FORK, size::META_ICON).color(t.p.accent_soft), count, t));
    }
    if let Some(parent) = parent_of(r) {
        let from = name_text(format!("from {}", data.name_of(parent)), "from", t.font.caption).color(t.p.muted);
        let badge = lineage(glyph(&FORKED_FROM, size::META_ICON).color(t.p.muted), from, t)
            .px(t.space.xs)
            .radius(radii::CONTROL)
            .border(size::BORDER, t.p.border);
        facts = facts.child(badge.shrink().min_w(size::ZERO));
    }
    let Some(meta) = data.meta.sessions.get(r.id.as_str()) else { return facts };
    if meta.note.is_some() {
        facts = facts.child(glyph(&NOTE, size::META_ICON).color(t.p.muted).key("note").label("Has a note"));
    }
    let shown = t.row_tags(points(s.sidebar.width()));
    let more = meta.tags.len().saturating_sub(shown);
    let chips = row().shrink().min_w(size::ZERO).gap(t.space.xs).center_y();
    facts = facts.child(chips.children(meta.tags.iter().take(shown).map(|tag| chip(tag, data.tag_color(tag), t))));
    if more > 0 {
        facts = facts.child(text(format!("+{more}")).key("more-tags").font(t.font.caption).color(t.p.muted));
    }
    facts
}

/// A lineage fact: its glyph (drawn, as fonts lack ⮌ and ⑂) before its text.
fn lineage(mark: El, says: El, t: &Theme) -> El {
    row().gap(t.space.xxs).center_y().child(mark).child(says)
}
