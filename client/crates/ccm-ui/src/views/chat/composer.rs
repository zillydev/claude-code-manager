//! The composer box: a rounded card on the surface whose border lightens while focus is inside it, the pasted or
//! dropped images' chips over a growing field, then the toolbar: the model chip (⌥P's menu), the paperclip, the context
//! figure and the one button. Every control beside the field keeps the caret where it is.

use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{El, SurfaceFit, Tx, auto_grow, col, el, row, text, text_input};

use super::activity::marker;
use super::{COMPOSER, COMPOSER_BOX, MODEL_CHIP};
use crate::chat::attach::{REMOVE_TOOLTIP, chip_label, is_image_path};
use crate::chat::button::{CONTEXT_TOOLTIP, Glyph, context_label};
use crate::chat::model::{CHIP_NAME, CHIP_TOOLTIP};
use crate::state::State;
use crate::state::chat::{on_composer_key, on_composer_paste};
use crate::tokens::chat::{
    ATTACHMENT_THUMB, COMPOSER_MAX_LINES, COMPOSER_MIN_LINES, COMPOSER_RADIUS, KEY_ICON, PAPERCLIP_ICON, SEND, SEND_ICON, STOP_ICON,
};
use crate::tokens::glyphs::CLOSE;
use crate::tokens::glyphs::chat::{ARROW_UP_BOLD, CORNER_DOWN_LEFT, PAPERCLIP, SQUARE_FILLED};
use crate::tokens::{Theme, Tone, opacity, radii, size};
use crate::views::parts::{button, glyph, hard_scrolling, provider_glyph};

/// The paperclip's tooltip: what it opens.
const ATTACH_TOOLTIP: &str = "Attach images (or paste or drop them in the box)";

/// The box under the dock's other slots; `narrow`: the pane is under 30 em, `max_h`: the field's tallest, `floor`: the
/// lines a short pane may squeeze it to, if any.
pub(super) fn composer(s: &State, narrow: bool, max_h: f32, floor: Option<usize>, t: &Theme) -> El {
    let p = t.p;
    let field = text_input(&s.chat.draft, t.font.t.prose)
        .key(COMPOSER)
        .label("Message")
        .color(p.text)
        .caret(p.text, p.composer_selection)
        .selection_color(p.composer_selection)
        .placeholder(s.chat_placeholder(), p.muted)
        .on_edit(|s: &mut State| &mut s.chat.draft)
        .on_input_change(|s: &mut State, _tx: &mut Tx| s.composer_changed())
        .on_submit(|s: &mut State, _tx: &mut Tx| drop(s.submit(false)))
        .on_input_key(on_composer_key)
        .on_input_paste(on_composer_paste)
        .on_focus_change(|s: &mut State, focused: bool, _tx: &mut Tx| s.focus_moved(KeyFocus::Composer, focused));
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
        .fill(p.surface)
        .border(size::BORDER, if s.chat.drop_hover { p.accent } else { p.border })
        .focus_within_ring(size::BORDER, -size::BORDER, p.muted)
        .on_drop_files(|s: &mut State, paths: &[std::path::PathBuf], _tx: &mut Tx| {
            s.chat_drop_hover(false);
            s.attach_files(paths.to_vec());
        })
        .accepts_files(is_image_path)
        .on_drop_hover(|s: &mut State, over: bool, _tx: &mut Tx| s.chat_drop_hover(over));
    // Keyed so a script can wait for the turn to settle before it quits (the quit guard asks while one runs).
    let idle = (!s.chat().is_some_and(|c| c.busy())).then(|| marker("chat-idle"));
    card.children(attachments(s, t)).child(field).child(toolbar(s, narrow, t)).children(idle)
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
            .on_press(move |s: &mut State| s.remove_attachment(at))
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
    Some(row().key("attachments").w_full().flex_wrap().gap(t.space.xs).px(t.space.md).pt(t.space.sm).children(chips))
}

/// The chip and paperclip at the left, the context figure and the one button at the right.
fn toolbar(s: &State, narrow: bool, t: &Theme) -> El {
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
        .on_press(State::toggle_model_menu)
        .children(mark)
        .child(text(s.chat_chip(narrow)).key("chip-text").shrink().truncate().font(t.font.t.meta).color(p.muted).group_color(p.text));
    let clip = button(row().key("attach").label("Attach images").help(ATTACH_TOOLTIP).h(size::TOOL).px(t.space.sm).center_y())
        .radius(radii::CONTROL)
        .hover_fill(p.hover)
        .hover_group()
        .preserve_focus_on_press(true)
        .on_press(|s: &mut State, tx: &mut Tx| s.pick_images(tx))
        .child(glyph(&PAPERCLIP, PAPERCLIP_ICON).color(p.muted).group_color(p.text));
    let left = row().key("toolbar-left").shrink().min_w(size::ZERO).gap(t.space.xs).center_y().child(chip).child(clip);
    let context = s
        .active_id()
        .and_then(|id| s.live_context(id))
        .map(|n| text(context_label(n, narrow)).key("context").help(CONTEXT_TOOLTIP).font(t.font.t.meta).color(p.muted));
    let right = row().key("toolbar-right").gap(t.space.md).center_y().children(context).child(action(s, t));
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

/// The one button: round Send (disabled over an empty box) and Stop (inverted), or a pill naming what Enter does.
fn action(s: &State, t: &Theme) -> El {
    let p = t.p;
    let b = s.chat_button();
    let role = b.role;
    let shell =
        button(row().key("chat-action").label(b.tooltip.clone()).h(SEND).center().radius(radii::PILL)).preserve_focus_on_press(true);
    // A pill already shows its label and ↵; only the round Send and Stop need the tooltip.
    let shell = if b.label.is_none() { shell.help(b.tooltip.clone()) } else { shell };
    let shell = match (b.label, b.glyph) {
        (Some(label), _) => shell
            .px(t.pill_pad())
            .gap(t.space.xs)
            .fill(p.accent_emphasis)
            .hover_fill(p.accent_emphasis_hover)
            .child(text(label).key("label").font(t.font.t.meta).color(p.on_accent))
            .child(glyph(&CORNER_DOWN_LEFT, KEY_ICON).color(p.on_accent)),
        (None, Glyph::Square) => shell.w(SEND).fill(p.text).child(glyph(&SQUARE_FILLED, STOP_ICON).color(p.bg)),
        (None, _) => shell
            .w(SEND)
            .fill(p.accent_emphasis)
            .hover_fill(p.accent_emphasis_hover)
            .child(glyph(&ARROW_UP_BOLD, SEND_ICON).color(p.on_accent)),
    };
    if b.enabled { shell.on_press(move |s: &mut State| s.press_chat_button(role)) } else { shell.opacity(opacity::DISABLED).disabled(true) }
}
