//! The ⌘/ sheet: on a faint tint over the window, a card up to 32 em wide titled `Keys in a chat session`, a row per
//! key: the keys in mono, what they do dim beside them. Esc, ⌘/ or a press outside closes it.

use crate::WindowShell;
use rune::{El, Tx, col, row, text};

use crate::chat::keys::{KEYS_TITLE, pane_keys};
use crate::state::State;
use crate::tokens::{Theme, radii, size};
use crate::views::parts::hard_scrolling;

pub(super) fn sheet(s: &State, t: &Theme) -> Option<El> {
    if !s.chat.keys_open {
        return None;
    }
    Some(keys_sheet(KEYS_TITLE, pane_keys(s.chat_provider()?), |w| w.session_mut().chat.keys_open = false, t))
}

/// `title` over a row per key, on a faint tint over any window.
pub(in crate::views) fn keys_sheet(title: &str, rows: Vec<(&'static str, String)>, dismiss: fn(&mut WindowShell), t: &Theme) -> El {
    let p = t.p;
    let widest = rows.iter().map(|(k, _)| k.chars().count()).max().unwrap_or_default();
    let lines = rows.into_iter().map(|(k, does)| {
        row()
            .key(format!("keys-row:{k}"))
            .w_full()
            .items_start()
            .py(t.space.xs)
            .child(text(k).key("keys").w(t.keys_column_w(widest)).mr(t.space.lg).font(t.font.t.mono_chip).color(p.text))
            .child(text(does).key("does").shrink().min_w(size::ZERO).wrap().font(t.font.t.meta).color(p.muted))
    });
    let title = text(title.to_owned()).key("keys-title").pb(t.space.sm).font(t.font.t.bubble).color(p.text);
    let card = col()
        .key("keys-sheet")
        .role("dialog")
        .label("Keys")
        .w_full()
        .max_w(t.dock_menu_w())
        .shrink()
        .min_h(size::ZERO)
        .px(t.space.md)
        .py(t.pill_pad())
        .radius(radii::CARD)
        .fill(p.surface)
        .border(size::BORDER, p.border)
        .shadow(size::SHADOW_Y, size::SHADOW_BLUR, p.shadow)
        .focusable(true)
        .no_focus_ring()
        .modal_tx(true, move |s: &mut WindowShell, _tx: &mut Tx| dismiss(s))
        .on_key_preview(WindowShell::preview)
        .child(title)
        .child(hard_scrolling(col().key("keys-rows").w_full().children(lines), t).w_full().shrink().min_h(size::ZERO));
    let tint = col().key("keys-scrim").absolute(size::ZERO, size::ZERO).w_full().h_full().center().padding(t.keys_sheet_inset());
    tint.fill(p.scrim_faint).child(card)
}
