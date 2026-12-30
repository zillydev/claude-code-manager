//! A Todos window: the list and the selected todo side by side, each under a header of its own, or one of the two where
//! only one fits, and the surfaces over them. `row` is the todo's row everywhere in the app.

mod bar;
pub(super) mod controls;
mod detail;
mod dialogs;
mod files;
mod list;
mod menu;
mod new;
mod notes;
mod picker;
pub(super) mod row;
mod subs;

use crate::WindowShell;
use ccm_domain::backend::transcript::ImageSource;
use rune::{Cx, Drag, El, Tx, col, row as line};

use super::chat::keys_sheet;
use super::shell::split_handle;
use super::transcript::lightbox::over_window;
use crate::state::TodosState;
use crate::state::todos::{KEYS_TITLE, TODO_KEYS};
use crate::tokens::layout::points;
use crate::tokens::{Theme, size, theme};

pub(crate) fn window(s: &TodosState, cx: &mut Cx<WindowShell>) -> El {
    s.redraws.set(s.redraws.get() + 1);
    let t = theme(&s.shared().config(), cx.system_dark());
    let base = col()
        .key("root")
        .w_full()
        .min_w(size::ZERO)
        .h_full()
        .fill(t.p.bg)
        .on_key_preview(WindowShell::preview)
        .on_layout_tx(|w: &mut WindowShell, rect, tx: &mut Tx| w.todos_mut().window_at(rect, tx))
        .child(panes(s, &t));
    let sheet = s.keys_open.then(|| {
        let rows = TODO_KEYS.iter().map(|(k, does)| (*k, (*does).to_owned())).collect();
        keys_sheet(KEYS_TITLE, rows, |w| w.todos_mut().keys_open = false, &t)
    });
    let picture = s.files.open_image().and_then(|image| over_window(image, ImageSource::Live, &s.files.zoom, cx, &t));
    super::window_root()
        .on_paste_content(|w: &mut WindowShell, content, _tx| {
            w.todos_mut().attach_pasted(content);
        })
        .child(base)
        .children(s.new.as_ref().map(|n| new::sheet(s, n, &t)))
        .children(s.picker.as_ref().map(|p| picker::picker(s, p, &t)))
        .children(s.menu.as_ref().map(|m| menu::menu(s, m, &t)))
        .children(sheet)
        .children(picture)
        .children(s.exit().filter(|e| !e.saving).map(|e| dialogs::exit(s, e, &t)))
}

/// The list and the todo, or the one that has the window. Either way a pane is the same element, so a field in it keeps
/// the keyboard as the window narrows or widens round it.
fn panes(s: &TodosState, t: &Theme) -> El {
    let both = s.split.both();
    let listed = both || !s.alone();
    let side = listed.then(|| {
        let side = col().key("todos-side").h_full().fill(t.p.surface).child(bar::list_bar(s, t)).child(list::list(s, t));
        let side = side.children(list::pill(s, t));
        if both { side.w(points(s.split.width())) } else { side.grow(size::FILL).min_w(size::ZERO) }
    });
    let handle = both.then(|| {
        split_handle("todos-handle", "Resize the list", &s.split, t)
            .on_drag(|w: &mut WindowShell, drag: &mut Drag, _tx: &mut Tx| w.todos_mut().split.drag(drag))
    });
    let main = (both || s.alone()).then(|| {
        let main = col().key("todos-main").grow(size::FILL).min_w(size::ZERO).h_full();
        main.child(detail::detail(s, t)).children((!listed).then(|| list::pill(s, t)).flatten())
    });
    line().key("todos-panes").w_full().grow(size::FILL).min_h(size::ZERO).children(side).children(handle).children(main)
}
