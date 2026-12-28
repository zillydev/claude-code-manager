//! The list's controls over a hairline: the name box (its own ✕ while it holds text) with Settings and Hide sidebar beside it, then one wrapping line
//! of "+ New" (a start screen in the filtered workspace or folder, or for a new workspace under the filtered space or
//! repo, else the popover first), the project selector with Open in Zed while it names one folder, the tag filter, the time
//! and provider filters behind their glyphs, and one ✕ that clears every filter.

use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{Direction, El, Icon, Tx, col, row, text};

use super::super::parts::{boxed as field_box, button, field_clear, field_line, glyph, hairline, input, provider_glyph, tool};
use crate::chat::NEW_BUTTON;
use crate::list::projects::{groups, pick_label};
use crate::state::menus::{FILTER_ROW, provider_filter_label};
use crate::state::{Menu, State};
use crate::tokens::glyphs::chat::CHEVRON_DOWN;
use crate::tokens::glyphs::{CLOCK, CLOSE, COLLAPSE, LAYERS, SERVER, SETTINGS, ZED};
use crate::tokens::{Theme, Tone, radii, size};

/// The name box's key.
const FILTER_FIELD: &str = "session-filter";

pub(super) fn bar(s: &State, t: &Theme) -> El {
    let top = row().key("filter-top").w_full().gap(t.space.xs).center_y().child(name_box(s, t)).child(sidebar_tools(t));
    let mut bar = col().key("filter-bar").w_full().padding(t.space.sm).gap(t.space.xs).child(top).child(controls(s, t));
    if let Some(failure) = s.zed_error() {
        bar = bar.child(text(failure.error.clone()).key("zed-error").role("alert").wrap().w_full().font(t.font.caption).color(t.p.danger));
    }
    col().w_full().child(bar).child(hairline(t))
}

/// The name box, with a ✕ at its right while it holds text that empties it and leaves the other filters set.
fn name_box(s: &State, t: &Theme) -> El {
    let (label, hint) = if s.data().has_remotes() {
        ("Filter sessions by name, work or machine", "Filter sessions, work, machines…")
    } else {
        ("Filter sessions by name or work", "Filter sessions…")
    };
    let field = input(&s.filters.text, t.font.control, FILTER_FIELD, label, hint, t)
        .single_line()
        .grow(size::FILL)
        .min_w(size::ZERO)
        .on_edit(|s: &mut State| &mut s.filters.text)
        .on_input_change(|s: &mut State, _tx: &mut Tx| s.filters_changed())
        .on_focus_change(|s: &mut State, focused: bool, _tx: &mut Tx| s.focus_moved(KeyFocus::Other, focused));
    let mut line =
        field_line("session-filter-box", field, |s: &mut State| s.filters.text.focused = true, t).grow(size::FILL).min_w(size::ZERO);
    if !s.filters.text.text.is_empty() {
        line = line.child(field_clear("session-filter-clear", "Clear the name filter", t).on_press(State::clear_filter_text));
    }
    field_box(line, t)
}

/// Settings (⌘,) and Hide sidebar (⌘B), unboxed beside the name box.
pub(in crate::views) fn sidebar_tools(t: &Theme) -> El {
    let plain = |key: &str, label: &str, i: &'static Icon| {
        button(row().key(key).label(label).size(size::TOOL, size::TOOL).center().radius(radii::CONTROL).hover_fill(t.p.hover))
            .child(glyph(i, size::TAB_ICON).color(t.p.muted))
    };
    row()
        .key("sidebar-tools")
        .gap(t.space.xxs)
        .center_y()
        .child(plain("open-settings", "Settings (⌘,)", &SETTINGS).on_press(State::open_settings))
        .child(plain("sidebar-collapse", "Hide sidebar (⌘B)", &COLLAPSE).on_press(State::toggle_sidebar))
}

/// The split button, then the filters' triggers and the ✕ while any filter is set; a narrow sidebar wraps them.
fn controls(s: &State, t: &Theme) -> El {
    let f = &s.filters;
    let tags = if f.tags.is_empty() { "Tags".to_owned() } else { format!("Tags · {}", f.tags.len()) };
    let time = format!("Time: {}", f.window.map_or("Any time", |w| w.label()));
    let provider = match f.provider {
        Some(p) => provider_glyph(p, size::FILTER_ICON, Tone::Accent, t),
        None => glyph(&LAYERS, size::FILTER_ICON).color(t.p.muted),
    };
    let mut line =
        row()
            .key(FILTER_ROW)
            .w_full()
            .flex_wrap()
            .gap(t.space.xs)
            .center_y()
            .child(new_session(s, t))
            .child(work_filter(s, t))
            .child(boxed_trigger(Menu::Tags, "Tag filter", !f.tags.is_empty(), t).child(control_text(tags, !f.tags.is_empty(), t)))
            .child(
                boxed_trigger(Menu::Time, &time, f.window.is_some(), t)
                    .child(glyph(&CLOCK, size::FILTER_ICON).color(if f.window.is_some() { t.p.accent } else { t.p.muted })),
            )
            .child(
                boxed_trigger(Menu::Provider, &format!("Provider: {}", provider_filter_label(f.provider)), f.provider.is_some(), t)
                    .child(provider),
            )
            .children(machine(s, t));
    if !f.is_empty() {
        line = line.child(tool("filters-clear", "Clear every filter", &CLOSE, t).help("Clear every filter").on_press(State::clear_filters));
    }
    line
}

/// The machine filter's trigger, only while a remote is configured: its server glyph in the accent while set.
fn machine(s: &State, t: &Theme) -> Option<El> {
    let data = s.data();
    if !data.has_remotes() {
        return None;
    }
    let set = s.filters.machine.as_ref();
    let says = set.map_or_else(|| "All machines".to_owned(), |m| data.label_of(m));
    let icon = glyph(&SERVER, size::FILTER_ICON).color(if set.is_some() { t.p.accent } else { t.p.muted });
    Some(boxed_trigger(Menu::Machine, &format!("Machine: {says}"), set.is_some(), t).child(icon))
}

/// "+ New" filled in the accent, its hover a wash over the fill; it says what a space's or a repo's filter has it make.
fn new_session(s: &State, t: &Theme) -> El {
    let makes = s.lazy_target().map(|target| {
        let (name, place) = target.says(&s.data().projects);
        format!("{name} in {place}")
    });
    new_button(Menu::NewSession, "New session", makes, t, State::new_session_here)
}

/// A tab's "+ New", whose popover hangs from `menu`'s anchor; `makes` says what a press makes without asking.
pub(in crate::views) fn new_button(menu: Menu, label: &str, makes: Option<String>, t: &Theme, press: fn(&mut State, &mut Tx)) -> El {
    let button = button(row().key(menu.anchor()).label(label).px(t.space.sm).py(t.space.xs).center_y())
        .hover_fill(t.p.on_accent_hover)
        .on_press(press)
        .child(text(NEW_BUTTON).key("value").font(t.font.control).color(t.p.on_accent));
    let button = match makes {
        Some(makes) => button.help(makes),
        None => button,
    };
    let shell = row().key(format!("{}-button", menu.anchor())).clip_rounded(radii::CONTROL).radius(radii::CONTROL);
    shell.fill(t.p.accent_emphasis).child(button)
}

/// The project selector, and Open in Zed beside it while the filter names exactly one folder; one unit, so a wrap
/// never parts them.
pub(in crate::views) fn work_filter(s: &State, t: &Theme) -> El {
    let places = s.data().places();
    let set = s.work_pick().is_some();
    let label = s.work_pick().map_or_else(|| s.all_work().to_owned(), |p| pick_label(p, &groups(s.rows()), &places, &s.data().projects));
    let folder = s.filter_folder().filter(|_| !s.on_automations());
    let widest = if folder.is_some() { size::PICKER_BESIDE_ZED_W } else { size::PICKER_MAX_W };
    let picker = boxed_trigger(Menu::Project, "Work filter", set, t)
        .help("Work filter (⌘P)")
        .shrink()
        .min_w(size::ZERO)
        .child(control_text(label, set, t).key("project-label").dir(Direction::Auto).shrink().max_w(widest).truncate());
    // The one selector that stands alone says it opens, as the pinned target draws it.
    let picker =
        if s.on_automations() { picker.gap(t.space.xs).child(glyph(&CHEVRON_DOWN, size::META_ICON).color(t.p.muted)) } else { picker };
    let unit = row().key("project-unit").shrink().min_w(size::ZERO).gap(t.space.xs).center_y().child(picker);
    match folder {
        Some(folder) => {
            let zed = boxed(row().key("open-in-zed").label(format!("Open {} in Zed", places.show(&folder))), false, t)
                .on_press(State::open_in_zed)
                .child(glyph(&ZED, size::FILTER_ICON).color(t.p.muted));
            unit.child(zed)
        }
        None => unit,
    }
}

/// A bordered trigger that opens `menu`, in the accent while its filter is `set`.
fn boxed_trigger(menu: Menu, label: &str, set: bool, t: &Theme) -> El {
    boxed(row().key(menu.anchor()).label(label), set, t).on_press(move |s: &mut State| s.open_menu(menu))
}

fn boxed(el: El, set: bool, t: &Theme) -> El {
    let edge = if set { t.p.accent } else { t.p.border };
    button(el.px(t.space.xs).py(t.space.xs).center_y().radius(radii::CONTROL).fill(t.p.bg).border(size::BORDER, edge)).hover_fill(t.p.hover)
}

fn control_text(says: String, set: bool, t: &Theme) -> El {
    text(says).key("value").font(t.font.control).color(if set { t.p.accent } else { t.p.text })
}
