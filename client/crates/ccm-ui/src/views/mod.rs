//! The window's views: the shell (sidebar, resize handle, main pane) over the overlay layer, all under a root whose
//! key preview routes shortcuts while something has focus (`AppSpec::on_key` routes them while nothing does). Keys
//! here are what tests and `--script` runs aim at.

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

use rune::{Cx, El, col, el};

use crate::state::{State, Surface, keys};
use crate::tokens::theme;

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.view_stats.view_ran();
    let t = theme(s.config(), cx.system_dark());
    let base = col()
        .key("root")
        .w_full()
        .h_full()
        .fill(t.p.bg)
        .on_key_preview(keys::on_preview)
        .on_layout_tx(State::window_at)
        .on_mount(State::mounted)
        .child(shell::shell(s, &t));
    // The find popup is not modal and sits under every surface; Rune's active modal is the last mounted one, so
    // surfaces follow it in the order they stack.
    let popup = find::popup(s, cx, &t);
    let dock = chat::overlays(s, cx, &t);
    let overlays = s.overlays.layers().iter().flat_map(|layer| match &layer.surface {
        Surface::Settings => vec![settings::settings(s, &t)],
        Surface::Guard(g) => vec![guard::dialog_for(s, g, &t)],
        Surface::Menu(menu) => vec![sessions::menu(s, *menu, &t)],
        Surface::RowMenu(menu) => sessions::row_menu(s, menu, &t),
        Surface::TurnMenu(menu) => transcript::turn_menu::turn_menu(s, menu, &t),
        Surface::Details => details::details(s, &t).into_iter().collect(),
        Surface::Editor(editor) => vec![sessions::editor(s, editor, &t)],
        Surface::ConfirmDelete(ids) => vec![sessions::confirm(s, ids, &t)],
        Surface::Lightbox(id) => transcript::lightbox::lightbox(s, *id, &t).into_iter().collect(),
        Surface::Lineage(focus) => vec![lineage::tree(s, focus, &t)],
    });
    el().key("app-root").w_full().h_full().child(base).children(popup).children(dock).children(overlays)
}
