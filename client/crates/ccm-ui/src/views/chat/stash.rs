//! The Prompt Stash popover over the composer box (⌘S on an empty box with 2+ stashes, or clicking the toolbar Stash
//! chip): lists stashed drafts newest first with 1–2 line previews, relative timestamps, image attachment chips (or a
//! warning chip when a sidecar blob is missing), Pop/Swap and Delete buttons, and dynamic footer key hints. Like the
//! `/` and model menus, it never takes focus from the composer box.

use crate::WindowShell;
use ccm_domain::backend::composer::{StashAttachment, StashEntry};
use rune::{Cx, El, SurfaceFit, col, el, row, text};

use super::model::close_outside;
use super::slash::{foot, room, surface};
use super::{COMPOSER_BOX, STASH_CHIP};
use crate::chat::stash::{attachment_label, preview_lines, relative_time};
use crate::state::State;
use crate::state::catalog::{Picture, blob_gone};
use crate::state::chat::reveal::{self, STASH_POPOVER};
use crate::tokens::chat::{STASH_DELETE, STASH_DELETE_ICON, STASH_RAIL, STASH_THUMB};
use crate::tokens::glyphs::IMAGE_OFF;
use crate::tokens::glyphs::chat::{ARCHIVE, TRASH};
use crate::tokens::transcript::{BOTTOM_RULE, TOP_RULE};
use crate::tokens::{Theme, radii, size};
use crate::views::parts::{button, glyph, padded_scrolling};

/// The open Prompt Stash popover anchored above `COMPOSER_BOX`.
pub(super) fn popover(s: &State, cx: &Cx<WindowShell>, t: &Theme) -> Option<El> {
    let panel = s.chat.stash.as_ref()?;
    let entries = s.stashes();
    if entries.is_empty() {
        return None;
    }
    let p = t.p;
    let has_draft = s.box_has_content();
    let now_ms = s.shared().now_ms();
    let active_id = panel.active().or_else(|| entries.first().map(|e| e.id.as_str()));

    let shell = surface(STASH_POPOVER, COMPOSER_BOX, s, cx, t).role("listbox").label("Stashed prompts").padding(size::BORDER);
    let shell = shell.on_any_press(close_outside(cx.layout(STASH_CHIP), |w: &mut WindowShell| w.session_mut().close_stash()));
    let shell = match room(s, cx, COMPOSER_BOX) {
        Some(room) => shell.max_h(t.dock_menu_h(room)),
        None => shell,
    };

    let head = header(entries.len(), t);
    let rows = entries.iter().enumerate().map(|(i, e)| {
        let active = active_id == Some(e.id.as_str());
        let prev_active = i > 0 && entries.get(i - 1).is_some_and(|prev| active_id == Some(prev.id.as_str()));
        stash_row(s, e, active, i > 0 && !prev_active, has_draft, now_ms, t)
    });
    let list = padded_scrolling(col().key("stash-rows").w_full().py(t.space.xs).children(rows), t).w_full().shrink().min_h(size::ZERO);
    let keys = foot("stash-foot", crate::chat::stash::foot(has_draft).to_owned(), t).border_sides(TOP_RULE, p.border);
    Some(shell.child(head).child(list).child(keys))
}

fn header(count: usize, t: &Theme) -> El {
    let p = t.p;
    let count_badge = row()
        .key("stash-header-count")
        .px(t.space.xs)
        .py(t.space.xxs)
        .radius(radii::CONTROL)
        .fill(p.highlight)
        .child(text(count.to_string()).font(t.font.t.tabular).color(p.muted));
    let clear = (count >= 2).then(|| {
        button(row().key("stash-clear-all").label("Clear all").help("Drop all stashed prompts in this session"))
            .px(t.space.xs)
            .py(t.space.xxs)
            .radius(radii::CONTROL)
            .hover_fill(p.hover)
            .hover_group()
            .preserve_focus_on_press(true)
            .on_press(|w: &mut WindowShell| w.session_mut().clear_stashes())
            .child(text("Clear all").font(t.font.detail).color(p.muted).group_color(p.danger))
    });
    row()
        .key("stash-header")
        .w_full()
        .px(t.space.md)
        .py(t.space.sm)
        .gap(t.space.xs)
        .center_y()
        .border_sides(BOTTOM_RULE, p.border)
        .child(glyph(&ARCHIVE, size::META_ICON).color(p.muted))
        .child(text("Stashed prompts").font(t.font.control_strong).color(p.text))
        .child(count_badge)
        .child(text("· this session").font(t.font.detail).color(p.dim))
        .child(el().grow(size::FILL).min_w(size::ZERO))
        .children(clear)
}

fn stash_row(s: &State, entry: &StashEntry, active: bool, divider: bool, has_draft: bool, now_ms: i64, t: &Theme) -> El {
    let p = t.p;
    let (primary, secondary, image_only) = preview_lines(entry);
    let hover_id = entry.id.clone();
    let pop_id = entry.id.clone();
    let pop_btn_id = entry.id.clone();
    let drop_id = entry.id.clone();

    let title_ink = if image_only { p.muted_on(active) } else { p.text };
    let title_font = if active && !image_only { t.font.t.meta_strong } else { t.font.t.meta };
    let line1 = text(primary.clone()).key("stash-preview").w_full().truncate().font(title_font).color(title_ink);
    let line2 = secondary.map(|s2| text(s2).key("stash-preview-more").w_full().truncate().font(t.font.detail).color(p.muted_on(active)));
    let chips = (!entry.attachments.is_empty()).then(|| {
        let items = entry.attachments.iter().enumerate().map(|(idx, a)| attachment_chip(s, a, idx, t));
        row().key("stash-attachments").w_full().flex_wrap().gap(t.space.xs).pt(t.space.xxs).children(items)
    });

    let body = col()
        .key("stash-body")
        .grow(size::FILL)
        .min_w(size::ZERO)
        .gap(t.space.xxs)
        .preserve_focus_on_press(true)
        .on_press(move |s: &mut WindowShell| s.session_mut().pop_stash(&pop_id))
        .child(line1)
        .children(line2)
        .children(chips);

    let when = text(relative_time(entry.at_ms, now_ms)).key("stash-time").font(t.font.t.tabular).color(p.muted_on(active));
    let pop_btn = active.then(|| {
        let label = if has_draft { "Swap ↵" } else { "Pop ↵" };
        let help = if has_draft { "Swap with current draft (Enter)" } else { "Restore to composer (Enter)" };
        button(row().key("stash-pop").label(label).help(help))
            .h(STASH_DELETE)
            .px(t.chip_pad())
            .center()
            .radius(radii::CONTROL)
            .fill(p.hover)
            .border(size::BORDER, p.accent)
            .preserve_focus_on_press(true)
            .on_press(move |s: &mut WindowShell| s.session_mut().pop_stash(&pop_btn_id))
            .child(text(label).font(t.font.detail).color(p.accent))
    });
    // With a draft in the box a bare ⌫ edits it, so only ⌘⌫ drops.
    let drop_help = if has_draft { "Delete stashed prompt (⌘⌫)" } else { "Delete stashed prompt (⌫)" };
    let drop_btn = button(row().key("stash-drop").label("Drop").help(drop_help))
        .size(STASH_DELETE, STASH_DELETE)
        .center()
        .radius(radii::CONTROL)
        .border(size::BORDER, if active { p.border } else { p.clear })
        .hover_border(p.danger)
        .hover_group()
        .preserve_focus_on_press(true)
        .on_press(move |s: &mut WindowShell| s.session_mut().drop_stash(&drop_id))
        .child(glyph(&TRASH, STASH_DELETE_ICON).color(p.muted_on(active)).group_color(p.danger));

    let right = row().key("stash-actions").gap(t.space.xs).center_y().child(when).children(pop_btn).child(drop_btn);
    let rail = el().key("stash-rail").w(STASH_RAIL).self_stretch().radius(radii::EMPH).fill(if active { p.accent } else { p.clear });

    let content = row()
        .key("stash-content")
        .grow(size::FILL)
        .min_w(size::ZERO)
        .px(t.space.sm)
        .py(t.space.sm)
        .gap(t.space.sm)
        .items_start()
        .child(body)
        .child(right);

    let card = row()
        .key(reveal::stash_row(&entry.id))
        .role("option")
        .label(primary)
        .checked(active)
        .w_full()
        .radius(radii::CONTROL)
        .on_hover(move |s: &mut WindowShell| s.session_mut().hover_stash(&hover_id))
        .child(rail)
        .child(content);
    let card = if active { card.fill(p.highlight).border(size::BORDER, p.accent) } else { card.hover_fill(p.hover) };

    let wrapped = col().w_full().px(t.space.xs).py(t.space.xxs).child(card);
    if divider && !active { wrapped.border_sides(TOP_RULE, p.border) } else { wrapped }
}

fn attachment_chip(s: &State, a: &StashAttachment, index: usize, t: &Theme) -> El {
    let p = t.p;
    let (name, size_str) = attachment_label(a, index);
    if let Some(Picture::Missing(why)) = s.stash_blob(&a.blob) {
        let (says, help) = if blob_gone(&why) {
            ("missing", "Attachment blob missing from stash cache".to_owned())
        } else {
            ("unreadable", format!("Couldn't read the attachment: {why}"))
        };
        return row()
            .key(format!("stash-att-{index}"))
            .shrink()
            .min_w(size::ZERO)
            .gap(t.space.xs)
            .px(t.chip_pad())
            .py(t.space.xxs)
            .center_y()
            .radius(radii::CONTROL)
            .fill(p.inset)
            .border(size::BORDER, p.warning)
            .help(help)
            .child(glyph(&IMAGE_OFF, size::META_ICON).color(p.warning))
            .child(text(format!("{name} · {says}")).shrink().truncate().font(t.font.detail).color(p.warning));
    }
    let thumb = s
        .stash_thumb(&a.blob)
        .and_then(|th| th.image)
        .map(|pic| el().key("thumb").size(STASH_THUMB, STASH_THUMB).radius(radii::EMPH).pixels_fit(pic.0.pixels(), SurfaceFit::Fill));
    row()
        .key(format!("stash-att-{index}"))
        .shrink()
        .min_w(size::ZERO)
        .gap(t.space.xs)
        .px(t.chip_pad())
        .py(t.space.xxs)
        .center_y()
        .radius(radii::CONTROL)
        .fill(p.inset)
        .border(size::BORDER, p.border)
        .children(thumb)
        .child(text(name).shrink().truncate().font(t.font.detail).color(p.text))
        .child(text(format!("· {size_str}")).font(t.font.caption).color(p.dim))
}
