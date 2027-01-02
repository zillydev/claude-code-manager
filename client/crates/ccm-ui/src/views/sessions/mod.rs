//! The Sessions tab (⌘1): the name box, the new-session button and the filters, then the sort header over the session
//! list, one row per session the filters admit in the sort's order with the archived ones folded at its end, and the
//! footer counting them, under the last archive's Undo for a while. With rows picked, the footer offers to archive or delete them; the answer is reported over the list until dismissed. The tab's menus, a
//! session's actions menu, its editors and the delete confirm draw in the overlay layer.

mod archive_card;
mod archived;
mod chrome;
mod confirm;
mod editors;
mod filters;
mod menu;
mod picker;
mod picker_edit;
mod row;
mod row_menu;
mod tag_editor;

use crate::WindowShell;
use std::borrow::Cow;

use rune::{El, col, el, row, text};

use super::parts::{scrolling, tool};
use crate::state::archive::Entry;
use crate::state::session_list::LIST;
use crate::state::{Deleted, State};
use crate::tokens::glyphs::CLOSE;
use crate::tokens::motion::STILL_GROWTH;
use crate::tokens::{Theme, Tone, size};

pub(super) use confirm::confirm;
pub(super) use editors::editor;
pub(super) use filters::{new_button, sidebar_tools, work_filter, work_trigger};
pub(super) use menu::{check, key_hints, menu, section_head};
pub(super) use picker::{alias_hit, inset, label as picker_label, lead, pill, project_actions, row_button};
pub(super) use row_menu::row_menu;

pub(super) fn pane(s: &State, t: &Theme) -> El {
    let theme = *t;
    let rows = col()
        .key("session-list")
        .w_full()
        .growth(STILL_GROWTH)
        .virtual_rows(
            s.entries_len(),
            t.row_h,
            |s: &WindowShell, at| s.session().entry_key(at).map_or(Cow::Borrowed(""), Cow::Owned),
            move |s: &WindowShell, at| match s.session().entry(at) {
                Some(Entry::Session(r)) => row::session_row(s.session(), r, &theme),
                Some(Entry::Fold) => archived::fold(s.session(), &theme),
                None => el(),
            },
        )
        .virtual_rows_version(s.list_version());
    let rows = if s.list_scroll.at_top() { rows.no_scroll_anchor() } else { rows };
    let offset = s.list_scroll.offset();
    let viewport = col().key(LIST).role("listbox").w_full().grow(size::FILL).min_h(size::ZERO).child(rows);
    let list = scrolling(viewport.on_scroll_offset(move |at| _ = offset.set(at.offset[1])), t);
    let mut pane = col().child(filters::bar(s, t)).child(chrome::sort_bar(s, t)).children(menu::unread_filter(s, t));
    if let Some(report) = s.delete_report() {
        pane = pane.child(delete_report(s, report, t));
    }
    pane.child(list).children(archived::strip(s, t)).child(chrome::footer(s, t))
}

/// What the backend said to this window's delete: what went, what was refused and why, and its warnings.
fn delete_report(s: &State, report: &Deleted, t: &Theme) -> El {
    let gone = match report.sessions.len() {
        1 => "Deleted 1 session.".to_owned(),
        n => format!("Deleted {n} sessions."),
    };
    let refused = report.refused.iter().map(|(id, why)| line(&format!("Not deleted: {} ({why})", s.data().name_of(id)), Tone::Warning, t));
    let warnings = report.warnings.iter().map(|w| line(w, Tone::Warning, t));
    let dismiss =
        tool("delete-report-dismiss", "Dismiss", &CLOSE, t).on_press(|w: &mut WindowShell| w.session_mut().dismiss_delete_report());
    let lines =
        col().grow(size::FILL).min_w(size::ZERO).gap(t.space.xxs).child(line(&gone, Tone::Text, t)).children(refused).children(warnings);
    row().key("delete-report").role("status").w_full().px(t.space.sm).py(t.space.xs).gap(t.space.xs).child(lines).child(dismiss)
}

fn line(message: &str, tone: Tone, t: &Theme) -> El {
    text(message.to_owned()).wrap().w_full().font(t.font.control).color(t.p.tone(tone))
}
