//! What frames the session list: the sort header over it (Project, Title, Updated, Tokens; the sorted column in the
//! accent with its arrow) and the footer under it, counting what shows beside the Usage button or, while rows are
//! picked, offering to delete them.

use crate::WindowShell;
use rune::{El, col, el, row, text};

use super::super::parts::{button, hairline};
use super::super::usage::{FOOTER, usage_button};
use crate::list::Column;
use crate::state::State;
use crate::state::workers::workers;
use crate::tokens::{Theme, radii, size};

pub(super) fn sort_bar(s: &State, t: &Theme) -> El {
    let columns = Column::ALL.map(|column| {
        let sorted = s.sort.column == column;
        let ink = if sorted { t.p.accent } else { t.p.muted };
        let column_button = button(
            row()
                .key(column.key())
                .label(format!("Sort by {}", column.label()))
                .grow(size::FILL)
                .min_w(size::ZERO)
                .px(t.space.xs)
                .py(t.space.xs)
                .gap(t.space.xxs)
                .center_y(),
        )
        .checked(sorted)
        .on_press(move |s: &mut WindowShell| s.session_mut().sort_by(column))
        .child(text(column.label()).key("label").shrink().truncate().font(t.font.caption).color(ink));
        // The arrow never shrinks, so a narrow sidebar cuts the label and keeps the direction in view.
        let arrow = if s.sort.descending { "↓" } else { "↑" };
        if sorted { column_button.child(text(arrow).key("sort-arrow").font(t.font.caption).color(ink)) } else { column_button }
    });
    let header = row().key("sort-bar").role("toolbar").label("Sort").w_full().fill(t.p.bg).children(columns);
    col().w_full().child(header).child(hairline(t))
}

/// "N/M sessions · K workers" and the Usage button, or "N selected · Delete · Clear" while rows are picked.
pub(super) fn footer(s: &State, t: &Theme) -> El {
    let n = s.selection().len();
    let line = if n == 0 {
        let attached = s.workers.listed_attached();
        let more = if attached == 0 { String::new() } else { format!(" · {}", workers(attached)) };
        let says = format!("{}/{} sessions{more}", s.visible_len(), s.listed_len());
        row()
            .key("list-count")
            .w_full()
            .pl(t.space.sm)
            .pr(t.space.xs)
            .py(t.space.xxs)
            .gap(t.space.sm)
            .center_y()
            .child(text(says).key("count").shrink().truncate().font(t.font.caption).color(t.p.muted))
            .child(el().grow(size::FILL))
            .child(usage_button(s, t))
    } else {
        let delete = button(
            row()
                .key("bulk-delete")
                .label(format!("Delete {n} sessions"))
                .px(t.space.sm)
                .py(t.space.xxs)
                .radius(radii::CONTROL)
                .border(size::BORDER, t.p.danger),
        )
        .hover_fill(t.p.hover)
        .on_press(|w: &mut WindowShell| w.session_mut().ask_delete())
        .child(text("Delete").font(t.font.control).color(t.p.danger));
        let clear =
            button(row().key("bulk-clear").label("Clear the selection (Esc)").px(t.space.sm).py(t.space.xxs).radius(radii::CONTROL))
                .hover_fill(t.p.hover)
                .on_press(|w: &mut WindowShell| w.session_mut().clear_selection())
                .child(text("Clear").font(t.font.control).color(t.p.muted));
        row()
            .key("bulk-bar")
            .role("toolbar")
            .w_full()
            .px(t.space.sm)
            .py(t.space.xs)
            .gap(t.space.sm)
            .center_y()
            .child(text(format!("{n} selected")).key("bulk-count").shrink().truncate().font(t.font.control).color(t.p.text))
            .child(el().grow(size::FILL))
            .child(delete)
            .child(clear)
    };
    col().key(FOOTER).w_full().child(hairline(t)).child(line)
}
