//! The in-session find bar between the header and the transcript: the query field (its border in the accent while
//! focused), the case, whole-word and regex toggles, the tool-calls toggle, ‹ and › (dim and inert with no match), the
//! count (`n/N` with `n` a field to type a match number into, `0/0`, or `Invalid regex` with the engine's reason), ↗ to
//! search every session for the query, and ✕. No button takes focus from the field, so Escape there still closes the
//! bar.

use crate::WindowShell;
use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{Align, El, Icon, Key, KeyEvent, Tx, el, row, text, text_input};

use crate::state::{State, Toggle};
use crate::tokens::glyphs::{CASE, CHEVRON_LEFT, CHEVRON_RIGHT, CLOSE_THIN, GLOBE, REGEX, WHOLE_WORD, WRENCH};
use crate::tokens::transcript::{FIND_COUNTER_MIN, FIND_ICON};
use crate::tokens::{Theme, Tone, opacity, radii, size};
use crate::views::parts::{button, glyph};

/// The bar's query field.
pub const FIELD: &str = "find-bar-field";

pub fn bar(s: &State, t: &Theme) -> Option<El> {
    let b = &s.find_bar;
    if !b.is_open() {
        return None;
    }
    let p = t.p;
    let field = text_input(&b.query, t.font.item)
        .key(FIELD)
        .label("Find in session")
        .single_line()
        .grow(size::FILL)
        .min_w(size::ZERO)
        .px(t.space.sm)
        .py(t.space.xs)
        .radius(radii::CONTROL)
        .fill(p.bg)
        .border(size::BORDER, if b.query.focused { p.accent } else { p.border })
        .focus_border(p.accent)
        .color(p.text)
        .selection_color(p.text_selection)
        .placeholder("Find in session", p.dim)
        .on_edit(|s: &mut WindowShell| &mut s.session_mut().find_bar.query)
        .on_input_change(|s: &mut WindowShell, _tx: &mut Tx| s.session_mut().bar_edited())
        .on_input_key(|w: &mut WindowShell, ev, tx| on_query_key(w.session_mut(), ev, tx))
        .on_focus_change(|s: &mut WindowShell, focused: bool, _tx: &mut Tx| s.session_mut().focus_moved(KeyFocus::FindField, focused));
    let none = s.transcript_view().search().active().is_none();
    let toggle = |key: &str, label: &str, icon: &'static Icon, which: Toggle| {
        tool(key, label, icon, b.is_on(which), false, t).on_press(move |s: &mut WindowShell| s.session_mut().find_toggle(which))
    };
    let step = |key: &str, label: &str, icon: &'static Icon, forward: bool| {
        let el = tool(key, label, icon, false, none, t);
        if none { el } else { el.on_press(move |s: &mut WindowShell| _ = s.session_mut().find_step(forward)) }
    };
    let bar = row()
        .key("find-bar")
        .role("search")
        .w_full()
        .px(t.space.md)
        .py(t.space.xs + t.space.xxs)
        .gap(t.space.xs)
        .center_y()
        .fill(p.surface)
        .child(field)
        .child(toggle("find-bar-case", "Match case", &CASE, Toggle::Case))
        .child(toggle("find-bar-word", "Whole word", &WHOLE_WORD, Toggle::Word))
        .child(toggle("find-bar-regex", "Regular expression", &REGEX, Toggle::Regex))
        .child(rule(t))
        .child(toggle("find-bar-tools", "Include tool calls & results (expands them when navigated to)", &WRENCH, Toggle::Tools))
        .child(rule(t))
        .child(step("find-bar-prev", "Previous match (⇧Enter · ⌘⇧G)", &CHEVRON_LEFT, false))
        .child(step("find-bar-next", "Next match (Enter · ⌘G)", &CHEVRON_RIGHT, true))
        .child(count(s, t))
        .child(rule(t))
        .child(
            tool(
                "find-bar-everywhere",
                "Search all sessions with this query (global find, pinned to this session)",
                &GLOBE,
                false,
                false,
                t,
            )
            .on_press(|w: &mut WindowShell| w.session_mut().find_everywhere()),
        )
        .child(
            tool("find-bar-close", "Close (Esc)", &CLOSE_THIN, false, false, t)
                .on_press(|s: &mut WindowShell, tx: &mut Tx| _ = s.session_mut().close_find(tx)),
        );
    Some(bar)
}

/// Enter steps forward, ⇧Enter back.
fn on_query_key(s: &mut State, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    matches!(ev.key, Key::Enter) && !s.find_bar.query.is_composing() && s.find_step(!ev.mods.shift)
}

/// A bar button: never focused by a press, so the field keeps focus; on, it sits on the hover fill in the accent, and
/// off, hovering lifts its icon to the text colour.
fn tool(key: &str, label: &str, icon: &'static Icon, on: bool, inert: bool, t: &Theme) -> El {
    let p = t.p;
    let mark = glyph(icon, FIND_ICON).color(if on { p.accent } else { p.muted });
    let mark = if on || inert { mark } else { mark.group_color(p.text) };
    let b = row().key(key).label(label).help(label).px(t.space.xs + t.space.xxs).py(t.space.xs).center().radius(radii::CONTROL);
    let b = button(b.hover_group()).preserve_focus_on_press(true).child(mark);
    let b = if on { b.fill(p.hover) } else { b };
    if inert { b.opacity(opacity::DISABLED) } else { b.hover_fill(p.hover) }
}

fn rule(t: &Theme) -> El {
    el().w(size::BORDER).h_full().mx(t.space.xs).fill(t.p.border)
}

/// `n/N` with `n` editable, `0/0`, or `Invalid regex` in the error colour, its reason for assistive tools and as a tip.
fn count(s: &State, t: &Theme) -> El {
    let (b, p) = (&s.find_bar, t.p);
    let f = t.font.t.tabular;
    let shell = row().key("find-bar-count").min_w(FIND_COUNTER_MIN).justify_center().center_y();
    if let Some(why) = b.error() {
        return shell.child(
            text("Invalid regex").key("find-bar-error").label(why.to_owned()).help(why.to_owned()).font(f).color(p.tone(Tone::Danger)),
        );
    }
    let search = s.transcript_view().search();
    let Some(active) = search.active() else { return shell.child(text("0/0").key("find-bar-total").font(f).color(p.muted)) };
    let total = search.hits().len();
    let index = text_input(&b.index, f)
        .key("find-bar-index")
        .label("Match number")
        .single_line()
        .w(t.index_w(total))
        .px(t.space.xxs)
        .radius(radii::CONTROL)
        .fill(p.bg)
        .border(size::BORDER, p.border)
        .hover_border(p.muted)
        .focus_border(p.accent)
        .color(p.text)
        .align(Align::Center)
        .placeholder((active + 1).to_string(), p.text)
        .on_edit(|s: &mut WindowShell| &mut s.session_mut().find_bar.index)
        .on_input_change(|s: &mut WindowShell, _tx: &mut Tx| s.session_mut().index_edited())
        .on_input_key(|w: &mut WindowShell, ev, tx: &mut rune::Tx| w.session_mut().on_index_key(ev, tx))
        .on_focus_change(|s: &mut WindowShell, focused: bool, _tx: &mut Tx| s.session_mut().index_focus(focused));
    shell.child(index).child(text(format!("/{total}")).key("find-bar-total").font(f).color(p.muted))
}
