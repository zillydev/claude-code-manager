//! The chat dock under the transcript: a column centred to the reading column plus its padding, so its content lines up
//! with the turns, never scrolling. Top to bottom: the notices, the waiting card, the queue tray, the activity row
//! (always its height, its background tasks' chip at its right end) and the composer box; over it hang the menus, the
//! tasks' panel and the keys sheet. A new session's start screen holds the same dock between its folder's facts and
//! its recent sessions until the first send.

mod activity;
mod card;
mod composer;
mod keys;
pub(super) use keys::keys_sheet;
mod lazy;
mod model;
mod notice;
mod queue;
mod slash;
mod start;
mod stash;
mod tasks;

use crate::WindowShell;
use rune::{Cx, El, Tx, col};

use crate::state::State;
use crate::state::chat::{DOCK, DockPart};
use crate::tokens::chat::{COMPOSER_MAX_EMS, DOCK_SHELF_SHADOW};
use crate::tokens::transcript::TOP_RULE;
use crate::tokens::{Theme, size};

pub use start::{lazy as lazy_start, start};

/// The box's field, which focus and the caret name.
pub const COMPOSER: &str = "composer";
/// The box around it, which the `/` menu hangs over.
pub const COMPOSER_BOX: &str = "composer-box";
/// The model chip, which opens its menu.
pub const MODEL_CHIP: &str = "model-chip";
/// What the model menu hangs over: the chip's height, from the box's left edge.
pub const MODEL_ANCHOR: &str = "model-anchor";
/// The toolbar's Prompt Stash chip.
pub const STASH_CHIP: &str = "stash-chip";

/// What hangs over the dock: the argument hint after the caret, the `/` or model menu over the box, the stash popover,
/// the background tasks' panel over its chip, and the ⌘/ sheet.
pub fn overlays(s: &State, cx: &Cx<WindowShell>, t: &Theme) -> Vec<El> {
    if s.chat_provider().is_none() {
        return Vec::new();
    }
    let mut out = slash::ghost(s, cx, t);
    out.extend(slash::menu(s, cx, t));
    out.extend(model::menu(s, cx, t));
    out.extend(stash::popover(s, cx, t));
    out.extend(tasks::panel(s, cx, t));
    out.extend(keys::sheet(s, t));
    out
}

/// The dock for the shown session, centred across the pane; `raised` lifts it onto a distinct shelf when scrolled up.
pub(super) fn dock(root: &crate::WindowShell, raised: bool, t: &Theme) -> Option<El> {
    let s = root.session();
    s.chat_provider()?;
    let [_, _, w, h] = s.chat.pane();
    // Before the pane's first layout its size is unknown: the dock draws wide, the box at its usual cap.
    let narrow = w > size::ZERO && t.chat_narrow(w);
    let compact = w > size::ZERO && t.chat_compact_actions(w);
    let max_h = if h > size::ZERO { t.composer_max_h(h) } else { t.em(COMPOSER_MAX_EMS) };
    let dock_h = (h > size::ZERO).then(|| t.dock_max_h(h));
    let notices = notice::notices(s, t).map(|n| n.on_layout_tx(laid(DockPart::Notices)));
    let room = dock_h.map(|d| t.card_room(d, notices.is_some().then(|| s.notices_h())));
    let (card, tray) = (card::card(root, (h > size::ZERO).then(|| t.request_max_h(h)), room, raised, t), queue::tray(s, raised, t));
    // The queue tray gives up its rows before the box its lines; a card and the
    // box both give way down to their floors, Rune having no shrink weights to make the card go first.
    let box_floor = (card.is_some() || tray.is_none()).then(|| {
        let others = [notices.is_some().then(|| s.notices_h()), card.is_some().then(|| s.card_floor())];
        t.composer_floor_lines(dock_h, &others.into_iter().flatten().collect::<Vec<_>>())
    });
    let slots = col()
        .key(DOCK)
        .w_full()
        .px(t.dock_pad_x())
        .pt(t.dock_pad_top())
        .pb(t.dock_pad_bottom())
        .gap(t.dock_gap())
        .children(notices)
        .children(card)
        .children(tray)
        .child(activity::activity(s, narrow, t))
        .child(composer::composer(s, (narrow, compact), max_h, box_floor, raised, t));
    let slots = match t.dock_max_w() {
        Some(w) => slots.max_w(w),
        None => slots,
    };
    // The transcript keeps its share of a short pane; the queue tray is what shrinks to make the dock fit.
    let slots = match dock_h {
        Some(h) => slots.max_h(h),
        None => slots,
    };
    let row = col().key("dock-row").w_full().items_center().child(slots);
    let row = if raised {
        row.fill(t.p.surface).border_sides(TOP_RULE, t.p.dim).shadow(DOCK_SHELF_SHADOW.0, DOCK_SHELF_SHADOW.1, t.p.shadow_small)
    } else {
        row
    };
    Some(row)
}

/// The layout report of the dock's `part`, which its floors are measured from.
fn laid(part: DockPart) -> impl Fn(&mut WindowShell, [f32; 4], &mut Tx) + 'static {
    move |s: &mut WindowShell, rect, tx: &mut Tx| s.session_mut().dock_laid(part, rect, tx)
}
