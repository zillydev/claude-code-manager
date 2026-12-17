//! The sidebar, on the surface: a strip of four icon tabs spanning its width (Sessions ⌘1, Bookmarks ⌘2, Find ⌘3,
//! Open ⌘4, the last badged with the CLIs the app runs) over the selected tab's pane, and under it an installed
//! update's notice. Each pane's state lives in the window's state, so it survives a switch.

use rune::{El, col, el, row, text};

use super::parts::{button, glyph, hairline};
use super::{bookmarks, find, open, sessions, update};
use crate::state::{State, Tab};
use crate::tokens::glyphs;
use crate::tokens::layout::points;
use crate::tokens::{Theme, radii, size};

pub(super) fn sidebar(s: &State, t: &Theme) -> El {
    let pane = match s.sidebar.tab {
        Tab::Sessions => sessions::pane(s, t),
        Tab::Bookmarks => bookmarks::pane(s, t),
        Tab::Find => find::pane(s, t),
        Tab::Open => open::pane(s, t),
    };
    col()
        .key("sidebar")
        .w(points(s.sidebar.width()))
        .h_full()
        .fill(t.p.surface)
        .child(tab_strip(s, t))
        .child(hairline(t))
        .child(pane.key(s.sidebar.tab.pane()).w_full().grow(size::FILL).min_h(size::ZERO))
        .children(update::notice(s, t))
}

fn tab_strip(s: &State, t: &Theme) -> El {
    row()
        .key("tab-strip")
        .role("tablist")
        .w_full()
        .h(t.tab_strip_h)
        .px(t.space.sm)
        .py(t.space.xs)
        .gap(t.space.xs)
        .children(Tab::ALL.map(|tab| tab_button(s, tab, s.sidebar.tab == tab, t)))
}

fn tab_button(s: &State, tab: Tab, selected: bool, t: &Theme) -> El {
    let i = match tab {
        Tab::Sessions => &glyphs::SESSIONS_TAB,
        Tab::Bookmarks => &glyphs::BOOKMARK,
        Tab::Find => &glyphs::FIND,
        Tab::Open => &glyphs::OPEN,
    };
    let tint = if selected { t.p.accent } else { t.p.muted };
    let mut mark = el().size(size::TAB_ICON, size::TAB_ICON).child(glyph(i, size::TAB_ICON).color(tint));
    let mut label = tab.label().to_owned();
    if tab == Tab::Open
        && let Some((count, working)) = s.open_badge()
    {
        label = format!("{label}: {count} running");
        mark = mark.child(badge(count, working, t));
    }
    let b = button(row().key(tab.key()).label(label).grow(size::FILL).min_w(size::ZERO).h_full().center().radius(radii::CONTROL))
        .role("tab")
        .checked(selected)
        .hover_fill(t.p.hover)
        .on_press(move |s: &mut State| s.show_tab(tab))
        .child(mark);
    if selected { b.fill(t.p.hover) } else { b }
}

/// The count at the glyph's top right: green while a CLI is mid-turn.
fn badge(count: String, working: bool, t: &Theme) -> El {
    let (fill, ink) = if working { (t.p.working, t.p.on_working) } else { (t.p.border, t.p.text) };
    row()
        .key("open-badge")
        .absolute(size::BADGE_LEFT, -size::BADGE_RISE)
        .min_w(size::BADGE)
        .h(size::BADGE)
        .px(t.space.xxs)
        .center()
        .radius(radii::PILL)
        .fill(fill)
        .child(text(count).key("open-count").font(t.font.badge).color(ink))
}
