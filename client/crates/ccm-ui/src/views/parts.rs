//! Small pieces the views share: buttons that leave keyboard focus where it was, glyphs, status dots, chips, names,
//! text fields, notices, popovers and dialogs.

use crate::WindowShell;
use ccm_domain::Provider;
use rune::{Align, Cursor, Direction, El, Icon, ScrollSpec, TextEdit, TextStyle, Tx, col, el, icon, row, text, text_input};
use rune_kit::ScrollBar;

use crate::list::registry::Label;
use crate::tokens::glyphs::chat::TRIANGLE_ALERT;
use crate::tokens::glyphs::{self, CLOSE, Status};
use crate::tokens::{SHORT_TEXT_CHARS, Theme, Tone, bars, radii, size};

/// A Tab stop a click never focuses, so keys after the click still reach the window's router; Return presses it.
pub(super) fn button(el: El) -> El {
    el.role("button").focusable(true).keyboard_focus_only().press_on_return()
}

/// An icon. Unsnapped, so paint kept across a scroll never draws it a pixel off (Rune rounds a resting icon onto the
/// device grid apart from its row's scroll step).
pub(super) fn glyph(i: &'static Icon, edge: f32) -> El {
    icon(i, edge).pixel_snap(false)
}

/// A square button holding a glyph, labelled for assistive tools.
pub(super) fn tool(key: &str, label: &str, i: &'static Icon, t: &Theme) -> El {
    button(row().key(key).label(label).size(size::TOOL, size::TOOL).center().radius(radii::CONTROL).hover_fill(t.p.hover))
        .child(glyph(i, size::TOOL_ICON).color(t.p.muted))
}

/// A small bordered button in `tone` (an inline card's and a banner's); the one ↵ takes among several is `lit`, its
/// edge in the accent.
pub(super) fn choice(key: &str, label: &str, tone: Tone, lit: bool, t: &Theme) -> El {
    let edge = match tone {
        _ if lit => t.p.accent,
        Tone::Danger => t.p.danger,
        _ => t.p.border,
    };
    button(row().key(key).label(label).h(size::TOOL).px(t.space.sm).center().radius(radii::CONTROL))
        .preserve_focus_on_press(true)
        .border(size::BORDER, edge)
        .hover_fill(t.p.hover)
        .child(text(label.to_owned()).font(t.font.control).color(t.p.tone(tone)))
}

/// A labelled text button: bordered, its text dim.
pub(super) fn text_button(key: &str, label: &str, t: &Theme) -> El {
    button(row().key(key).label(label).px(t.space.md).py(t.space.xs).radius(radii::CONTROL).border(size::BORDER, t.p.border))
        .hover_fill(t.p.hover)
        .focus_border(t.p.accent)
        .child(text(label.to_owned()).font(t.font.control).color(t.p.muted))
}

/// A card of something that failed, `<name>-failed`: what did, `why` in its own words, then what is left and the ways on.
pub(super) fn failure_card(name: &str, title: &str, why: &str, rest: Vec<El>, t: &Theme) -> El {
    let p = t.p;
    let title = text(title.to_owned()).key(format!("{name}-title")).grow(size::FILL).min_w(size::ZERO).wrap();
    let mark = glyph(&TRIANGLE_ALERT, size::TOOL_ICON).color(p.danger);
    let title = row().w_full().gap(t.space.sm).center_y().child(mark).child(title.font(t.font.name).color(p.text));
    let why = text(why.to_owned()).key(format!("{name}-why")).w_full().wrap_anywhere().selectable(true).selection_color(p.text_selection);
    let why = why.font(t.font.mono_control).color(p.danger);
    let gap = t.space.xs + t.space.xxs;
    let rest = col().w_full().pl(size::TOOL_ICON + t.space.sm).gap(gap).child(why).children(rest);
    col()
        .key(format!("{name}-failed"))
        .role("alert")
        .w_full()
        .padding(t.space.md)
        .gap(gap)
        .radius(radii::CARD)
        .fill(p.tag_fill(p.danger))
        .border(size::BORDER, p.tag_border(p.danger))
        .child(title)
        .child(rest)
}

/// A dialog's main action, filled in `tone`'s emphasis (Save in the accent, Delete in danger).
pub(super) fn filled_button(key: &str, label: &str, tone: Tone, t: &Theme) -> El {
    button(row().key(key).label(label).px(t.space.md).py(t.space.xs).radius(radii::CONTROL).fill(t.p.emphasis(tone)))
        .child(text(label.to_owned()).font(t.font.control).color(t.p.on_accent))
}

/// A small bordered text button (`text-[10px] px-1.5 py-0.5`, its text dim; its border and text in the accent under
/// the pointer) whose `label` says more than its text, for assistive tools.
pub(super) fn small_button(key: &str, text_: &str, label: &str, t: &Theme) -> El {
    let pad = t.space.xs + t.space.xxs;
    button(row().key(key).label(label).px(pad).py(t.space.xxs).radius(radii::CONTROL).border(size::BORDER, t.p.border).hover_group())
        .hover_border(t.p.accent)
        .child(text(text_.to_owned()).font(t.font.caption).color(t.p.muted).group_color(t.p.accent))
}

/// A session's status dot `edge` points across; an idle session's is an empty slot as wide.
pub(super) fn dot(status: Status, edge: f32, t: &Theme) -> El {
    let slot = el().key("status").label(status.label()).size(edge, edge).radius(radii::PILL);
    match status.color(t.p) {
        Some(c) => slot.fill(c),
        None if status == Status::Offline => slot.border(size::RING, t.p.muted),
        None => slot,
    }
}

/// The capsule of tag `name` (stored colour `stored`): tinted in its colour and ringed in
/// it, its name in `font.caption` going in, and in the tag editor the × after it.
pub(super) fn chip_shell(key: String, name: &str, stored: &str, t: &Theme) -> El {
    let c = t.p.tag(stored, name);
    row()
        .key(key)
        .px(t.chip_pad())
        .py(t.space.xxs)
        .gap(t.space.xxs)
        .center_y()
        .radius(radii::PILL)
        .fill(t.p.tag_fill(c))
        .border(size::BORDER, t.p.tag_border(c))
}

/// A tag's chip in its colour, its name giving way to the row inside the drawn pill.
pub(super) fn chip(name: &str, stored: &str, t: &Theme) -> El {
    let says = text(name.to_owned()).font(t.font.caption).color(t.p.tag_ink(t.p.tag(stored, name)));
    let says = if short(name) { says } else { says.truncate().min_w(t.chip_text_w()) };
    let shell = chip_shell(format!("tag:{name}"), name, stored, t);
    if short(name) { shell.child(says) } else { shell.shrink().min_w(t.chip_min_w()).child(says) }
}

/// A fact's text `says` (saying `name`) that gives way to its row down to a few letters and an ellipsis; a name short
/// enough to fit that never shrinks.
pub(super) fn giving_way(says: El, name: &str, t: &Theme) -> El {
    if short(name) { says } else { says.truncate().min_w(t.min_text_w()) }
}

/// A project's label in `font` and `tone`, keyed `key`: its prefix gives way before its name, which is italic while the
/// project is untitled.
pub(super) fn project_label(label: &Label, key: &str, font: TextStyle, tone: Tone, t: &Theme) -> El {
    let ink = t.p.tone(tone);
    let name = if label.untitled { text(label.name.clone()).font(font.italic()) } else { text(label.name.clone()).font(font) };
    let name = giving_way(name, &label.name, t).key(key.to_owned()).color(ink);
    let Some(prefix) = &label.prefix else { return name };
    // The dot rides in the prefix: alone it draws narrower than a glyph.
    let before = giving_way(text(format!("{prefix} ·")).font(font), prefix, t).key(format!("{key}-prefix")).color(ink);
    let before = if short(prefix) { before } else { before.shrink_by(PREFIX_GIVES_WAY) };
    row().key(format!("{key}-label")).shrink().min_w(size::ZERO).gap(t.space.xs).center_y().child(before).child(name)
}

/// A label's prefix shrinks this many times faster than the name after it.
pub(super) const PREFIX_GIVES_WAY: f32 = 1000.0;

/// A project named at the end of a group's header, beside the session's name it gives way to.
pub(super) fn side_project(project: &str, t: &Theme) -> El {
    let says = giving_way(text(project.to_owned()), project, t).key("project").max_w(size::PROJECT_MAX_W).align(Align::End);
    says.font(t.font.control).color(t.p.muted)
}

/// A name short enough to show whole, which never gives way.
pub(super) fn short(name: &str) -> bool {
    name.chars().count() <= SHORT_TEXT_CHARS
}

/// A session's name or prompt, laid out in its own direction (a Hebrew title never mirrors the row around it) and
/// truncated at its logical end; the caller colours it.
pub(super) fn name_text(name: impl Into<String>, key: &str, font: TextStyle) -> El {
    text(name.into()).key(key).dir(Direction::Auto).shrink().truncate().font(font)
}

/// A text field's input as every field draws it, unboxed (a growing note puts the box round its scroller); the caller
/// adds what it does.
pub(super) fn input(edit: &TextEdit, font: TextStyle, key: &str, label: &str, placeholder: &str, t: &Theme) -> El {
    text_input(edit, font)
        .key(key)
        .label(label)
        .py(t.space.xs)
        .px(t.space.sm)
        .color(t.p.text)
        .selection_color(t.p.text_selection)
        .placeholder(placeholder, t.p.dim)
}

/// A field's box: the inset fill and border.
pub(super) fn boxed(el: El, t: &Theme) -> El {
    el.radius(radii::CONTROL).fill(t.p.inset).border(size::BORDER, t.p.border)
}

/// A single-line text field in its box.
pub(super) fn field(edit: &TextEdit, font: TextStyle, key: &str, label: &str, placeholder: &str, t: &Theme) -> El {
    boxed(input(edit, font, key, label, placeholder, t).single_line(), t)
}

/// A field's line inside its box, the field growing before what follows it; a press on the box around the field
/// focuses it (`focus`) rather than blurring it.
pub(super) fn field_line(key: &str, field: El, focus: fn(&mut WindowShell), t: &Theme) -> El {
    row().key(key).pr(t.space.xxs).center_y().cursor(Cursor::Text).preserve_focus_on_press(true).on_press(focus).child(field)
}

/// The ✕ at the right of a field's line that empties it, leaving keyboard focus in the field.
pub(super) fn field_clear(key: &str, label: &str, t: &Theme) -> El {
    let shape = row().key(key).label(label).help(label).size(size::FIELD_TOOL, size::FIELD_TOOL).center().radius(radii::CONTROL);
    button(shape.hover_fill(t.p.hover)).preserve_focus_on_press(true).child(glyph(&CLOSE, size::FIELD_TOOL_ICON).color(t.p.muted))
}

/// A one-line notice across the main pane, its text in `tone`; with `dismiss`, a ✕ that takes it away.
pub(super) fn notice(key: &str, message: &str, tone: Tone, dismiss: Option<fn(&mut WindowShell)>, t: &Theme) -> El {
    let says = text(message.to_owned()).key("text").wrap().grow(size::FILL).min_w(size::ZERO).font(t.font.control).color(t.p.tone(tone));
    let line = row()
        .key(key)
        .role("status")
        .w_full()
        .px(t.space.md)
        .py(t.space.sm)
        .gap(t.space.sm)
        .center_y()
        .radius(radii::CARD)
        .fill(t.p.surface)
        .border(size::BORDER, t.p.border)
        .child(says);
    match dismiss {
        Some(dismiss) => line.child(tool(&format!("{key}-dismiss"), "Dismiss", &CLOSE, t).on_press(dismiss)),
        None => line,
    }
}

/// A menu or popover's surface: raised, bordered and shadowed over what it hangs from.
pub(super) fn popover(el: El, t: &Theme) -> El {
    el.padding(t.space.xs).radius(radii::CARD).fill(t.p.raised).border(size::BORDER, t.p.border).shadow(
        size::SHADOW_Y,
        size::SHADOW_BLUR,
        t.p.shadow,
    )
}

/// A drawn menu's surface: `rounded`, its items reaching both edges, a focusable modal a press outside or Escape
/// closes, presses inside leaving focus where it was.
pub(super) fn menu_surface(el: El, t: &Theme) -> El {
    drawn_menu(el, |s| s.session_mut().close_menu(), t)
}

/// `menu_surface` in any window: `dismiss` closes it.
pub(super) fn drawn_menu(el: El, dismiss: fn(&mut WindowShell), t: &Theme) -> El {
    el.py(t.space.xs)
        .radius(radii::CONTROL)
        .fill(t.p.raised)
        .border(size::BORDER, t.p.border)
        .shadow(size::SHADOW_Y, size::SHADOW_BLUR, t.p.shadow)
        .focusable(true)
        .no_focus_ring()
        .preserve_focus_on_press(true)
        .modal_tx(true, move |s: &mut WindowShell, _tx: &mut Tx| dismiss(s))
}

/// A dialog's card: `width` wide, focusable and modal (a press outside and Escape call `dismiss`), with the keymap's
/// preview, since previews inside a modal walk only its focused ancestors.
pub(super) fn dialog(key: &str, role: &'static str, label: impl Into<String>, width: f32, dismiss: fn(&mut WindowShell), t: &Theme) -> El {
    col()
        .key(key)
        .role(role)
        .label(label)
        .w(width)
        .padding(t.space.lg)
        .gap(t.space.md)
        .radius(radii::CARD)
        .fill(t.p.raised)
        .border(size::BORDER, t.p.border)
        .shadow(size::SHADOW_Y, size::SHADOW_BLUR, t.p.shadow)
        .focusable(true)
        .no_focus_ring()
        .modal_tx(true, move |s: &mut WindowShell, _tx: &mut Tx| dismiss(s))
        .on_key_preview(WindowShell::preview)
}

/// The scrim a dialog's `card` sits centred on, over the whole window.
pub(super) fn scrim(key: &str, card: El, t: &Theme) -> El {
    col().key(key).absolute(size::ZERO, size::ZERO).w_full().h_full().center().fill(t.p.scrim).child(card)
}

/// A vertical scroll viewport with its affordances: edges that fade while content hides past them, and the classic
/// scroll bar in a gutter of its own.
#[track_caller]
pub(crate) fn scrolling(viewport: El, t: &Theme) -> El {
    hard_scrolling(viewport, t).scroll_edge_fade(size::SCROLL_FADE)
}

/// A vertical scroll viewport whose edges cut content off unfaded, for the chat dock's card, queue
/// and menus (a fade would veil a squeezed card's one row), with the classic scroll bar in a
/// gutter the area keeps at its right, so the thumb never covers a row, a word or a button.
#[track_caller]
pub(super) fn hard_scrolling(viewport: El, t: &Theme) -> El {
    let bar = bars::classic(t);
    viewport.scroll(ScrollSpec::default()).scroll_bar_styled(bar).pr(bar.strip())
}

/// `hard_scrolling` for rows whose right padding is wider than the bar: the bar draws over that padding while they
/// overflow, and rows that fit fill to the edge with no empty gutter.
#[track_caller]
pub(super) fn padded_scrolling(viewport: El, t: &Theme) -> El {
    viewport.scroll(ScrollSpec::default()).scroll_bar_styled(bars::classic(t).inside())
}

/// `padded_scrolling` with a slim bar and fading edges, for a Todos window's panes.
#[track_caller]
pub(super) fn slim_scrolling(viewport: El, t: &Theme) -> El {
    viewport.scroll(ScrollSpec::default()).scroll_bar_styled(bars::slim(t)).scroll_edge_fade(size::SCROLL_FADE)
}

/// A transcript's vertical scroll viewport (`spec` sticks it to the bottom while the reader follows it), with the
/// transcript's scroll bar over its rows' right whenever content overflows; any edge fade is the caller's.
#[track_caller]
pub(super) fn transcript_scrolling(viewport: El, spec: ScrollSpec, t: &Theme) -> El {
    viewport.scroll(spec).scroll_bar_styled(bars::transcript(t))
}

/// A session's provider mark in `tone`, small and monochrome beside a project.
pub(super) fn mono_provider(provider: Provider, tone: Tone, t: &Theme) -> El {
    provider_glyph(provider, size::PROVIDER_SMALL, tone, t)
}

/// A provider's mark `edge` points across in `tone`, named for assistive tools.
pub(super) fn provider_glyph(provider: Provider, edge: f32, tone: Tone, t: &Theme) -> El {
    let (mark, name) = glyphs::provider(provider);
    glyph(mark, edge).color(t.p.tone(tone)).key("provider").label(name)
}

/// A one-pixel rule across its parent, in the border colour.
pub(super) fn hairline(t: &Theme) -> El {
    el().w_full().h(size::BORDER).fill(t.p.border)
}
