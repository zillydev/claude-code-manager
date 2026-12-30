//! The open session's transcript under its header: one scroll across the pane holding the reading column (centred
//! at Settings' width, or the pane's), its rows a virtual list keyed by turn that sticks to the bottom while the reader
//! is there, keeps the reader's place when the width changes, and makes one selection of every body (copied without
//! the break opportunities a table cell's long path takes); and the ↑/↓ buttons floating over its bottom right.
//!
//! Every row is built by `row::build` from its row model and a `RowCtx`, never from `State`; the diffs its cards hold
//! and its head's hover actions come through `embed::Embed`, which the window's state implements (a `DiffView` reads
//! its state there). The list wraps each row in its gap, its jump flash, the report that feeds the height cache, its
//! hover and its right-click menu. Over the scroll's right edge sit the mark lane (the scroll making room for it) and
//! find's ruler; the fork this window just made sits over the first row.

mod actions;
pub mod banners;
mod body;
pub mod capture;
pub mod cards;
pub mod ctx;
pub mod embed;
pub mod find_bar;
mod jump;
mod lane;
pub mod lightbox;
mod live;
mod marks;
mod notes;
mod prose;
mod reply;
pub mod row;
mod ruler;
mod shots;
pub mod turn_menu;
mod user;

use crate::WindowShell;
use std::borrow::Cow;
use std::rc::Rc;

use rune::{El, PointerPress, ScrollFade, ScrollSpec, Tx, col, el, memo};

use crate::state::State;
use crate::state::row_menu::MenuAnchor;
use crate::state::transcript::{Row, RowKind, SCROLL};
use crate::tokens::motion::STILL_GROWTH;
use crate::tokens::opacity;
use crate::tokens::transcript::{BOTTOM_FADE_BLUR, BOTTOM_FADE_FULL_AT, BOTTOM_FADE_H, FLASH_RING, FOCUS_RING_ROOM, estimate};
use crate::tokens::{Theme, radii, size};
use crate::transcript::tables::BREAK;
use crate::views::parts::transcript_scrolling;
use ctx::RowCtx;

/// The rows' column, which the reading width bounds.
pub const ROWS: &str = "reading-column";

pub(super) fn transcript(s: &State, t: &Theme) -> El {
    let tv = s.transcript_view();
    let c = t.chat();
    let shows_lane = !tv.lane().is_empty();
    let cx = Rc::new(RowCtx::new(t, s.mode(), tv.text_w(t), tv.tables(), s.shown_models()));
    let build = Rc::clone(&cx);
    let mut rows = col()
        .key(ROWS)
        .w_full()
        .px(t.jump_room())
        .pt(c.pad_top)
        .pb(c.pad_bottom)
        .growth(STILL_GROWTH)
        .selection_group(true)
        .selection_copy(|sel| sel.text().contains(BREAK).then(|| sel.text().replace(BREAK, "")))
        .virtual_rows(
            tv.count(),
            estimate::ROW,
            |s: &WindowShell, at| Cow::Borrowed(s.session().transcript_view().row_key(at)),
            move |s: &WindowShell, at| row_at(s, at, &build),
        )
        .virtual_rows_version(tv.version())
        .virtual_row_estimates(|s: &WindowShell, at| s.session().transcript_view().row_estimate(at))
        .virtual_row_estimates_version(tv.estimates_version())
        .on_visible_rows(|s: &mut WindowShell, rows| s.session_mut().transcript_showing(rows))
        .on_layout_tx(|s: &mut WindowShell, rect, tx: &mut Tx| s.session_mut().transcript_content(rect, tx));
    if let Some(w) = t.reading_w {
        rows = rows.max_w(w + 2.0 * t.jump_room());
    }
    let viewport = col()
        .key(SCROLL)
        .w_full()
        .grow(size::FILL)
        .min_h(size::ZERO)
        .pl(c.pad_left)
        .pr(tv.pad_right(t))
        .items_center()
        .scroll_anchor()
        // Attached to the viewport before `transcript_scrolling` wraps it so the scrollbar and jump buttons stay sharp.
        .scroll_fade(ScrollFade::strength(BOTTOM_FADE_H).end_only().full_at(BOTTOM_FADE_FULL_AT).blur(BOTTOM_FADE_BLUR))
        // What Tab or a ⇧-arrow selection brings into view stops clear of the fade, a focus ring whole.
        .scroll_margin(BOTTOM_FADE_H)
        .on_at_bottom_if(|s: &mut WindowShell, at| s.session_mut().transcript_at_bottom(at))
        .on_layout_tx(|s: &mut WindowShell, rect, tx: &mut Tx| s.session_mut().transcript_viewport(rect, tx))
        .children(banners::fork_failed(s, t).map(|b| fork_slot(b, t)))
        .child(rows);
    let pane_w = tv.scroll.viewport().map_or(size::ZERO, |v| v[2]);
    let jump = jump::buttons(tv.scroll.buttons(), tv.unread(), t.jump_right(pane_w, shows_lane), &cx);
    let ruler = tv.scroll.viewport().and_then(|_| ruler::ruler(tv, &cx));
    let lane = lane::lane(tv, s.find_bar.is_open(), &cx);
    col()
        .key("transcript")
        .w_full()
        .grow(size::FILL)
        .min_h(size::ZERO)
        .child(transcript_scrolling(viewport, ScrollSpec::stick_bottom(), t))
        .child(landing_mark(tv.landing()))
        .children(lane)
        .children(ruler)
        .children(jump)
}

/// Nothing drawn, keyed anew by each landing: Rune reports a new element's layout wherever it is, while rows a landing
/// leaves where they stood report nothing.
fn landing_mark(landing: u64) -> El {
    let mark = el().key(format!("landing:{landing}")).size(size::ZERO, size::ZERO).absolute(size::ZERO, size::ZERO);
    mark.on_layout_tx(move |s: &mut WindowShell, _, tx: &mut Tx| s.session_mut().transcript_landed(landing, tx))
}

/// The fork's failure as the reading column's first piece, above the rows' own top padding.
fn fork_slot(banner: El, t: &Theme) -> El {
    let slot = col().key("fork-slot").w_full().px(t.jump_room()).pt(t.chat().pad_top).child(banner);
    match t.reading_w {
        Some(w) => slot.max_w(w + 2.0 * t.jump_room()),
        None => slot,
    }
}

/// Row `at` in its gap, ringed while a jump flashes it, reporting its height to the cache; its body is memoised on
/// `RowCtx::version`.
fn row_at(root: &crate::WindowShell, at: usize, cx: &RowCtx) -> El {
    let s = root.session();
    let tv = s.transcript_view();
    if let Some(row) = tv.entry(at).filter(|r| matches!(r.kind, RowKind::Live(_))) {
        return live_at(root, row, cx);
    }
    let Some((row, turn)) = tv.row(at).and_then(|r| Some((r, tv.turns().get(r.turn)?))) else { return col() };
    // The memo keys the root it wraps, so the builder's own root keeps its key one level down.
    // The head's actions read the window's menus and copies beyond the row, so they join the memo's version.
    let extension = tv.extension(&row.key);
    let version = (cx.version(row), actions::chrome(s, &row.key), extension.map(|e| e.rev));
    let body = memo(format!("body:{}", row.key), version, || {
        s.view_stats.row_built();
        let live = extension.map(|e| live::continued(row, turn, e, cx, root));
        clipped().child(row::build(row, turn, cx, root)).children(live)
    });
    let ring = col().key("ring").w_full().radius(radii::CONTROL).child(body);
    let ring = if tv.flashing() == Some(row.key.as_str()) { ring.outline(FLASH_RING, size::ZERO, cx.t.p.accent) } else { ring };
    let (key, menu_key, dark) = (row.key.clone(), row.key.clone(), cx.t.p.dark);
    let wrapper = col()
        .w_full()
        .pt(row::gap(row.gap, &cx.c))
        .on_layout_tx(move |s: &mut WindowShell, rect, tx: &mut Tx| s.session_mut().row_measured(&key, rect, tx))
        .on_secondary_press(move |s: &mut WindowShell, at: PointerPress, _tx: &mut Tx| {
            let s = s.session_mut();
            s.open_turn_menu(menu_key.clone(), MenuAnchor::Point(at), dark);
        })
        .child(ring);
    match tv.hover(&row.key).cloned() {
        // Live, so rows moving under a still pointer as the list scrolls never run the view.
        Some(hover) => wrapper.on_hover_change_any(move |inside, tx| {
            hover.set(if inside { opacity::SHOWN } else { opacity::HIDDEN });
            tx.live_only();
        }),
        None => wrapper,
    }
}

/// A live tail row in its gap, measured like any row; its body rebuilds only when its revision moves.
fn live_at(root: &crate::WindowShell, row: &Row, cx: &RowCtx) -> El {
    let s = root.session();
    let RowKind::Live(live) = &row.kind else { return col() };
    let body = memo(format!("body:{}", row.key), cx.version(row), || {
        s.view_stats.row_built();
        clipped().child(live::row(row, live, cx, root))
    });
    let key = row.key.clone();
    col()
        .w_full()
        .pt(row::gap(row.gap, &cx.c))
        .on_layout_tx(move |s: &mut WindowShell, rect, tx: &mut Tx| s.session_mut().row_measured(&key, rect, tx))
        .child(body)
}

/// A row's body, clipping what runs past the column sideways (a list nested deeper than the column is wide) but bled
/// into the column's padding and open above and below, so a focus ring round a control at its edge draws whole.
fn clipped() -> El {
    col().self_stretch().mx(-FOCUS_RING_ROOM).px(FOCUS_RING_ROOM).clip_x()
}
