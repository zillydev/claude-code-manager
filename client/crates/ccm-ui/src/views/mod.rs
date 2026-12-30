//! The window's views: the shell (sidebar, resize handle, main pane) over the overlay layer, all under a root whose
//! key preview routes shortcuts while something has focus (`AppSpec::on_key` routes them while nothing does) and
//! which takes a paste no field took. Keys here are what tests and `--script` runs aim at.

mod automations;
mod board;
mod bookmarks;
pub mod chat;
mod details;
mod find;
mod guard;
mod header;
mod lineage;
mod main_pane;
mod open;
pub(crate) mod parts;
mod sessions;
mod settings;
mod shell;
mod sidebar;
mod todos;
pub mod transcript;
mod update;
mod usage;
mod workers;
mod zed;

pub(crate) use todos::window as todos_view;

use crate::WindowShell;
use rune::{Anim, Cursor, Cx, El, col, el};

use crate::state::Surface;
use crate::tokens::motion::STILL;
use crate::tokens::{size, theme};

pub fn view(s: &crate::WindowShell, cx: &mut Cx<crate::WindowShell>) -> El {
    cx.press_cursor(Cursor::Pointer);
    let base = s.body.controller().view(s, cx);
    let mut root = base.on_mount(crate::WindowShell::mounted);
    if let Some(g) = s.guard() {
        let data = s.shared().guard_data();
        let t = theme(&s.shared().config(), cx.system_dark());
        root = root.child(guard::dialog_for(&data, g, &t));
    }
    root
}

pub(crate) fn session_view(root: &crate::WindowShell, cx: &mut Cx<crate::WindowShell>) -> El {
    let s = root.session();
    s.view_stats.view_ran();
    let t = theme(s.config(), cx.system_dark());

    let base = col()
        .key("root")
        .w_full()
        // The window sets the width. A min-content pass can leave baseline-aligned rows wrapped at its probe width.
        .min_w(size::ZERO)
        .h_full()
        .fill(t.p.bg)
        .on_key_preview(WindowShell::preview)
        .on_layout_tx(|w: &mut WindowShell, rect, tx: &mut rune::Tx| w.session_mut().window_at(rect, tx))
        .child(shell::shell(root, &t));
    // The find popup is not modal and sits under every surface; Rune's active modal is the last mounted one, so
    // surfaces follow it in the order they stack.
    let popup = find::popup(s, cx, &t);
    let usage = usage::usage_popover(s, &t);
    let dock = chat::overlays(s, cx, &t);
    let overlays = s.overlays.layers().iter().flat_map(|layer| match &layer.surface {
        Surface::Settings => vec![settings::settings(s, &t)],
        Surface::Guard(g) => vec![guard::dialog_for(s.data(), g, &t)],
        Surface::Menu(menu) => std::iter::once(sessions::menu(s, *menu, &t)).chain(sessions::project_actions(s, &t)).collect(),
        Surface::RowMenu(menu) => sessions::row_menu(s, menu, &t),
        Surface::TurnMenu(menu) => transcript::turn_menu::turn_menu(s, menu, &t),
        Surface::Details => details::details(s, &t).into_iter().collect(),
        Surface::Workers => workers::popover(s, &t).into_iter().collect(),
        Surface::Todos => board::popover(s, &t).into_iter().collect(),
        Surface::AutomationDetails => automations::details(s, &t).into_iter().collect(),
        Surface::Editor(editor) => vec![sessions::editor(s, editor, &t)],
        Surface::ConfirmDelete(ids) => vec![sessions::confirm(s, ids, &t)],
        Surface::Lightbox(id, source) => transcript::lightbox::lightbox(s, *id, *source, cx, &t).into_iter().collect(),
        Surface::Lineage(focus) => vec![lineage::tree(s, focus, &t)],
    });
    window_root()
        .on_paste_content(|w: &mut WindowShell, ev, tx| crate::state::chat::on_window_paste(w.session_mut(), ev, tx))
        .child(base)
        .children(popup)
        .children(usage)
        .children(dock)
        .children(overlays)
}

/// What a window's base and overlays sit in: under it every mount, unmount, layout and colour change lands in the frame
/// that commits it.
fn window_root() -> El {
    el().key("app-root").w_full().h_full().motion(STILL).instant_changes().hover_motion_within(Anim::INSTANT, Anim::INSTANT)
}
