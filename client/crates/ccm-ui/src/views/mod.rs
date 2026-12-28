//! The window's views: the shell (sidebar, resize handle, main pane) over the overlay layer, all under a root whose
//! key preview routes shortcuts while something has focus (`AppSpec::on_key` routes them while nothing does) and
//! which takes a paste no field took. Keys here are what tests and `--script` runs aim at.

mod automations;
mod bookmarks;
pub mod chat;
mod details;
mod find;
mod guard;
mod header;
mod lineage;
mod main_pane;
mod open;
mod parts;
mod sessions;
mod settings;
mod shell;
mod sidebar;
pub mod transcript;
mod update;
mod usage;
mod workers;
mod zed;

use rune::{Anim, Cursor, Cx, El, col, el};

use crate::state::{State, Surface, keys};
use crate::tokens::motion::STILL;
use crate::tokens::{size, theme};

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.view_stats.view_ran();
    let t = theme(s.config(), cx.system_dark());
    // Every enabled `on_press` control shows the hand; a `.disabled(true)` one keeps the arrow.
    cx.press_cursor(Cursor::Pointer);
    let base = col()
        .key("root")
        .w_full()
        // The window sets the width. A min-content pass can leave baseline-aligned rows wrapped at its probe width.
        .min_w(size::ZERO)
        .h_full()
        .fill(t.p.bg)
        .on_key_preview(keys::on_preview)
        .on_layout_tx(State::window_at)
        .on_mount(State::mounted)
        .child(shell::shell(s, &t));
    // The find popup is not modal and sits under every surface; Rune's active modal is the last mounted one, so
    // surfaces follow it in the order they stack.
    let popup = find::popup(s, cx, &t);
    let usage = usage::usage_popover(s, &t);
    let dock = chat::overlays(s, cx, &t);
    let overlays = s.overlays.layers().iter().flat_map(|layer| match &layer.surface {
        Surface::Settings => vec![settings::settings(s, &t)],
        Surface::Guard(g) => vec![guard::dialog_for(s, g, &t)],
        Surface::Menu(menu) => std::iter::once(sessions::menu(s, *menu, &t)).chain(sessions::project_actions(s, &t)).collect(),
        Surface::RowMenu(menu) => sessions::row_menu(s, menu, &t),
        Surface::TurnMenu(menu) => transcript::turn_menu::turn_menu(s, menu, &t),
        Surface::Details => details::details(s, &t).into_iter().collect(),
        Surface::Workers => workers::popover(s, &t).into_iter().collect(),
        Surface::AutomationSessions => automations::chats(s, &t).into_iter().collect(),
        Surface::AutomationDetails => automations::details(s, &t).into_iter().collect(),
        Surface::Editor(editor) => vec![sessions::editor(s, editor, &t)],
        Surface::ConfirmDelete(ids) => vec![sessions::confirm(s, ids, &t)],
        Surface::Lightbox(id, source) => transcript::lightbox::lightbox(s, *id, *source, cx, &t).into_iter().collect(),
        Surface::Lineage(focus) => vec![lineage::tree(s, focus, &t)],
    });
    // Under the root every mount, unmount, layout and colour change lands in the frame that commits it.
    el().key("app-root")
        .w_full()
        .h_full()
        .motion(STILL)
        .instant_changes()
        .hover_motion_within(Anim::INSTANT, Anim::INSTANT)
        .on_paste_content(crate::state::chat::on_window_paste)
        .child(base)
        .children(popup)
        .children(usage)
        .children(dock)
        .children(overlays)
}
