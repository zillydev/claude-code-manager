//! The composer box: a rounded card on the surface whose border lightens while focus is inside it, the pasted or
//! dropped images' chips over a growing field, then the toolbar: the model chip (⌥P's menu), the paperclip, the context
//! figure and the action buttons (Interrupt and Queue beside Steer mid-turn). Every control beside the field keeps the
//! caret where it is.

use crate::WindowShell;
use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{El, Icon, SurfaceFit, Tx, auto_grow, col, el, row, text, text_input};

use super::activity::marker;
use super::{COMPOSER, COMPOSER_BOX, MODEL_ANCHOR, MODEL_CHIP, STASH_CHIP};
use crate::chat::attach::{REMOVE_TOOLTIP, chip_label, is_image_path};
use crate::chat::button::{Button, CONTEXT_TOOLTIP, Glyph, Look, Role, context_label};
use crate::chat::model::{CHIP_NAME, CHIP_TOOLTIP};
use crate::chat::stash::chip_tooltip;
use crate::state::State;
use crate::state::catalog::Link;
use crate::state::chat::{on_composer_key, on_composer_paste};
use crate::tokens::chat::{
    ATTACHMENT_THUMB, COMPOSER_MAX_LINES, COMPOSER_MIN_LINES, COMPOSER_RADIUS, KEY_HINT_OPACITY, KEY_ICON, PAPERCLIP_ICON, SEND, SEND_ICON,
    STOP_ICON,
};
use crate::tokens::glyphs::CLOSE;
use crate::tokens::glyphs::chat::{ARCHIVE, ARROW_UP_BOLD, CORNER_DOWN_LEFT, LIST_PLUS, PAPERCLIP, SQUARE_FILLED, ZAP};
use crate::tokens::{Theme, Tone, opacity, radii, size};
use crate::views::parts::{button, glyph, hard_scrolling, provider_glyph};

/// The paperclip's tooltip: what it opens.
const ATTACH_TOOLTIP: &str = "Attach images (or paste or drop them in the box)";

/// The box under the dock's other slots; `narrow`: the pane is under 30 em, `compact`: too narrow for labelled pills
/// beside Steer, `max_h`: the field's tallest, `floor`: the lines a short pane may squeeze it to, if any.
pub(super) fn composer(s: &State, (narrow, compact): (bool, bool), max_h: f32, floor: Option<usize>, raised: bool, t: &Theme) -> El {
    let p = t.p;
    // A prompt on its way to a new workspace is not the box's to send any more.
    let ink = if s.lazy_sending() { p.muted } else { p.text };
    let field = text_input(&s.chat.draft, t.font.t.prose)
        .key(COMPOSER)
        .label("Message")
        .color(ink)
        .caret(ink, p.composer_selection)
        .selection_color(p.composer_selection)
        .placeholder(s.chat_placeholder(), p.muted)
        .on_edit(|s: &mut WindowShell| &mut s.session_mut().chat.draft)
        .on_input_change(|s: &mut WindowShell, _tx: &mut Tx| s.session_mut().composer_changed())
        .on_submit(|s: &mut WindowShell, _tx: &mut Tx| drop(s.session_mut().submit(false)))
        .on_input_key(|w: &mut WindowShell, ev, tx| on_composer_key(w.session_mut(), ev, tx))
        .on_input_paste(|w: &mut WindowShell, ev, tx| on_composer_paste(w.session_mut(), ev, tx))
        .on_focus_change(|s: &mut WindowShell, focused: bool, _tx: &mut Tx| s.session_mut().focus_moved(KeyFocus::Composer, focused));
    // A secret draws one bullet a character on one line, as a password field does (`state::chat::secret`).
    let field = if s.chat.draft.is_secure() { field.single_line().label("Secret answer") } else { field };
    let field = col()
        .key("field")
        .w_full()
        .px(t.space.md)
        .pt(t.space.sm)
        .shrink()
        .min_h(size::ZERO)
        .child(hard_scrolling(auto_grow(field, COMPOSER_MIN_LINES, COMPOSER_MAX_LINES).max_h(max_h), t));
    let card = col().key(COMPOSER_BOX).w_full();
    // Down to its floor, or its own lines when fewer (soft wraps aside); with images it keeps its height (their chips
    // wrap).
    let card = match floor.filter(|_| s.chat.attachments.is_empty()) {
        Some(lines) => card.shrink().min_h(t.composer_box_min_h(lines.min(s.chat.draft.text.split('\n').count()))),
        None => card,
    };
    let card = card
        .radius(COMPOSER_RADIUS)
        .fill(if raised { p.inset } else { p.surface })
        .border(size::BORDER, if s.chat.drop_hover { p.accent } else { p.border })
        .focus_within_ring(size::BORDER, -size::BORDER, p.muted)
        .on_drop_files(|s: &mut WindowShell, paths: &[std::path::PathBuf], _tx: &mut Tx| {
            let s = s.session_mut();
            s.chat_drop_hover(false);
            s.attach_files(paths.to_vec());
        })
        .accepts_files(is_image_path)
        .on_drop_hover(|s: &mut WindowShell, over: bool, _tx: &mut Tx| s.session_mut().chat_drop_hover(over));
    // Keyed so a script can wait for the turn to settle before it quits (the quit guard asks while one runs).
    let idle = (!s.chat().is_some_and(|c| c.busy())).then(|| marker("chat-idle"));
    card.children(attachments(s, t)).child(field).child(toolbar(s, narrow, compact, t)).children(idle)
}

/// The images waiting for the next send, each a thumbnail, its name and size, and its ×.
fn attachments(s: &State, t: &Theme) -> Option<El> {
    if s.chat.attachments.is_empty() {
        return None;
    }
    let chips = s.chat.attachments.iter().enumerate().map(|(at, a)| {
        let thumb = s.attachment_thumb(at).and_then(|th| th.image).map(|pic| {
            el().key("thumb").size(ATTACHMENT_THUMB, ATTACHMENT_THUMB).radius(radii::CONTROL).pixels_fit(pic.0.pixels(), SurfaceFit::Fill)
        });
        let says = text(chip_label(a.name.as_deref(), at, a.bytes)).key("name").shrink().truncate().font(t.font.t.meta).color(t.p.muted);
        let remove = button(row().key("remove").label(REMOVE_TOOLTIP).help(REMOVE_TOOLTIP).size(size::CHIP_CLOSE, size::CHIP_CLOSE))
            .center()
            .radius(radii::CONTROL)
            .hover_fill(t.p.hover)
            .preserve_focus_on_press(true)
            .on_press(move |s: &mut WindowShell| s.session_mut().remove_attachment(at))
            .child(glyph(&CLOSE, size::CHIP_CLOSE_ICON).color(t.p.muted));
        row()
            .key(format!("attachment-{at}"))
            .shrink()
            .min_w(size::ZERO)
            .gap(t.space.xs)
            .padding(t.space.xxs)
            .center_y()
            .radius(radii::CONTROL)
            .border(size::BORDER, t.p.border)
            .children(thumb)
            .child(says)
            .child(remove)
    });
    let chips = row().key("attachments").w_full().flex_wrap().gap(t.space.xs).px(t.space.md).pt(t.space.sm).children(chips);
    Some(if s.lazy_sending() { chips.opacity(opacity::DISABLED_SOFT) } else { chips })
}

/// The chip and paperclip at the left, the context figure and the action buttons at the right.
/// The offline draft's note gives way before the model chip.
const HELD_GIVES_WAY: f32 = 1000.0;

fn toolbar(s: &State, narrow: bool, compact: bool, t: &Theme) -> El {
    let p = t.p;
    let provider = s.chat_provider();
    let mark = provider.map(|provider| provider_glyph(provider, t.font.t.meta.size, Tone::Muted, t).group_color(p.text));
    let chip = button(row().key(MODEL_CHIP).label(provider.map_or("Model", |_| CHIP_NAME)).help(provider.map_or("", |_| CHIP_TOOLTIP)))
        .shrink()
        .min_w(size::ZERO)
        .gap(t.space.xs)
        .center_y()
        .px(t.chip_pad())
        .py(t.space.xxs)
        .radius(radii::CONTROL)
        .hover_fill(p.hover)
        .hover_group()
        .preserve_focus_on_press(true)
        .on_press(|w: &mut WindowShell| w.session_mut().toggle_model_menu())
        // Back over the toolbar's padding, to the box's edge.
        .child(el().key(MODEL_ANCHOR).pin(Some(-t.space.sm), Some(size::ZERO), None, Some(size::ZERO)))
        .children(mark)
        .child(text(s.chat_chip(narrow)).key("chip-text").shrink().truncate().font(t.font.t.meta).color(p.muted).group_color(p.text));
    let clip = button(row().key("attach").label("Attach images").help(ATTACH_TOOLTIP).h(size::TOOL).px(t.space.sm).center_y())
        .radius(radii::CONTROL)
        .hover_fill(p.hover)
        .hover_group()
        .preserve_focus_on_press(true)
        .on_press(|s: &mut WindowShell, tx: &mut Tx| s.session_mut().pick_images(tx))
        .child(glyph(&PAPERCLIP, PAPERCLIP_ICON).color(p.muted).group_color(p.text));
    let stash = stash_chip(s, narrow, t);
    let hint = stash_hint(s, narrow, t);
    let held = (s.active_link() == Link::Offline).then(|| {
        let says = text("Draft kept here · never auto-sent on reconnect").key("draft-held").shrink_by(HELD_GIVES_WAY).min_w(size::ZERO);
        says.truncate().font(t.font.t.meta).color(p.muted)
    });
    let left = row()
        .key("toolbar-left")
        .shrink()
        .min_w(size::ZERO)
        .gap(t.space.xs)
        .center_y()
        .child(chip)
        .child(clip)
        .children(stash)
        .children(hint)
        .children(held);
    let context = s
        .active_id()
        .and_then(|id| s.live_context(id))
        .map(|n| text(context_label(n, narrow)).key("context").help(CONTEXT_TOOLTIP).font(t.font.t.meta).color(p.muted));
    let actions = row().key("toolbar-actions").gap(t.space.xs).center_y().children(beside(s, compact, t)).child(action(s, t));
    let right = row().key("toolbar-right").gap(t.space.md).center_y().children(context).child(actions);
    row()
        .key("toolbar")
        .w_full()
        .px(t.space.sm)
        .pt(t.space.xs)
        .pb(t.space.sm)
        .gap(t.space.xs)
        .center_y()
        .child(left)
        .child(el().grow(size::FILL).min_w(size::ZERO))
        .child(right)
}

/// The Prompt Stash chip in the composer toolbar: hidden at 0, collapses to icon + count under `NARROW_EMS`.
fn stash_chip(s: &State, narrow: bool, t: &Theme) -> Option<El> {
    let count = s.stash_count();
    if count == 0 {
        return None;
    }
    let p = t.p;
    let open = s.chat.stash.is_some();
    let lit = open || s.chat.stash_hint.is_some();
    let icon_ink = if lit { p.accent } else { p.muted };
    let count_badge = if narrow {
        text(count.to_string()).key("stash-count").font(t.font.t.tabular).color(if lit { p.accent } else { p.text })
    } else {
        row()
            .key("stash-count-badge")
            .px(t.space.xs)
            .radius(radii::CONTROL)
            .fill(if lit { p.selection } else { p.highlight })
            .child(text(count.to_string()).key("stash-count").font(t.font.t.tabular).color(if lit { p.accent } else { p.text }))
    };
    let label = (!narrow).then(|| text("Stash").key("stash-label").font(t.font.t.meta).color(p.text));
    button(row().key(STASH_CHIP).label("Stashed prompts").help(chip_tooltip(count)).checked(open))
        .h(size::TOOL)
        .px(t.chip_pad())
        .gap(t.space.xs)
        .center_y()
        .radius(radii::CONTROL)
        .fill(p.hover)
        .border(size::BORDER, if lit { p.accent } else { p.border })
        .hover_border(p.accent)
        .hover_group()
        .preserve_focus_on_press(true)
        .on_press(|w: &mut WindowShell| w.session_mut().toggle_stash())
        .child(glyph(&ARCHIVE, PAPERCLIP_ICON).color(icon_ink).group_color(p.text))
        .children(label)
        .child(count_badge)
        .into()
}

/// Brief inline confirmation immediately after stashing with ⌘S; hides on narrow panes so the toolbar never crowds.
fn stash_hint(s: &State, narrow: bool, t: &Theme) -> Option<El> {
    if narrow || s.chat.stash_hint.is_none() || s.chat.stash.is_some() {
        return None;
    }
    Some(
        text("✓ Stashed · ⌘S to recall")
            .key("stash-hint")
            .shrink_by(HELD_GIVES_WAY)
            .min_w(size::ZERO)
            .truncate()
            .font(t.font.t.meta)
            .color(t.p.muted),
    )
}

/// The primary button: round Send (disabled over an empty box) and Stop (inverted), or a pill naming what Enter does.
fn action(s: &State, t: &Theme) -> El {
    action_button(s.chat_button(), "chat-action", t)
}

/// The pills beside Steer (or Queue when the CLI cannot steer) while a turn runs and the box has text: Interrupt and
/// Queue, labelled with their shortcuts, or their glyphs alone in a `compact` pane.
fn beside(s: &State, compact: bool, t: &Theme) -> Option<El> {
    let buttons = s.chat_side_buttons(compact);
    if buttons.is_empty() {
        return None;
    }
    let pills = buttons.into_iter().map(|b| {
        let key = if b.role == Role::Interrupt { "chat-interrupt" } else { "chat-queue" };
        action_button(b, key, t)
    });
    Some(row().key("chat-beside").gap(t.space.xs).center_y().children(pills))
}

fn action_button(b: Button, key: &str, t: &Theme) -> El {
    let p = t.p;
    let role = b.role;
    let mark = |ink| glyph(icon(b.glyph), icon_edge(b.glyph)).color(ink);
    let shell = button(row().key(key).label(b.tooltip.clone()).h(SEND).center().radius(radii::PILL)).preserve_focus_on_press(true);
    // A labelled pill already shows its words and keys; a round button needs the tooltip.
    let shell = if b.label.is_none() { shell.help(b.tooltip.clone()) } else { shell };
    let shell = match (b.look, b.label) {
        (Look::Primary, label) => {
            let shell = shell.fill(p.accent_emphasis).hover_fill(p.accent_emphasis_hover);
            match label {
                Some(label) => shell
                    .px(t.pill_pad())
                    .gap(t.space.xs)
                    .child(text(label).key("label").font(t.font.t.meta).color(p.on_accent))
                    .child(mark(p.on_accent)),
                None => shell.w(SEND).child(mark(p.on_accent)),
            }
        }
        (Look::Inverted, _) => shell.w(SEND).fill(p.text).child(mark(p.bg)),
        (look, label) => {
            let (border, hover, ink) = match look {
                Look::Danger => (p.interrupt_border(), p.interrupt_hover(), p.danger),
                _ => (p.border, p.hover, p.text),
            };
            let shell = shell.border(size::BORDER, border).hover_fill(hover).hover_group();
            match label {
                Some(label) => shell
                    .px(t.pill_pad())
                    .gap(t.space.sm)
                    .child(text(label).key("label").font(t.font.t.meta).color(ink))
                    .children(b.keys.map(|k| text(k).key("keys").font(t.font.t.meta).color(p.muted).opacity(KEY_HINT_OPACITY))),
                None if look == Look::Danger => shell.w(SEND).child(mark(p.danger)),
                None => shell.w(SEND).child(mark(p.muted).group_color(p.text)),
            }
        }
    };
    if b.enabled {
        shell.on_press(move |s: &mut WindowShell| s.session_mut().press_chat_button(role))
    } else {
        shell.opacity(opacity::DISABLED).disabled(true)
    }
}

fn icon(g: Glyph) -> &'static Icon {
    match g {
        Glyph::ArrowUp => &ARROW_UP_BOLD,
        Glyph::Square => &SQUARE_FILLED,
        Glyph::CornerDownLeft => &CORNER_DOWN_LEFT,
        Glyph::Zap => &ZAP,
        Glyph::ListPlus => &LIST_PLUS,
    }
}

fn icon_edge(g: Glyph) -> f32 {
    match g {
        Glyph::ArrowUp => SEND_ICON,
        Glyph::Square => STOP_ICON,
        Glyph::CornerDownLeft | Glyph::Zap | Glyph::ListPlus => KEY_ICON,
    }
}
