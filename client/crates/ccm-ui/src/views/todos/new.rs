//! New todo (N): a sheet over the window with a title and details to type straight into, and under them where it goes,
//! its tags, its files and Create.

use crate::WindowShell;
use ccm_domain::backend::todos::TodoScope;
use rune::{El, Tx, auto_grow, col, el, row, text};

use super::super::parts::{button, chip_shell, dialog, glyph, hairline, input, padded_scrolling, tool};
use super::controls::primary;
use crate::list::todos::scope_name;
use crate::state::TodosState;
use crate::state::todos::{MenuKind, NEW_BODY, NEW_TITLE, NewTodo, Purpose};
use crate::tokens::glyphs::chat::{CHEVRON_DOWN, PAPERCLIP};
use crate::tokens::glyphs::{CLOSE, PLUS};
use crate::tokens::{NOTE_LINES, TODO_LINES, Theme, ems, opacity, radii, size};

pub(super) fn sheet(s: &TodosState, new: &NewTodo, t: &Theme) -> El {
    let foot = row().w_full().px(t.space.lg).py(t.space.md).gap(t.space.md).center_y().child(goes(s, new, t)).child(create(new, t));
    let most = s.split.window_w().map_or(f32::MAX, |w| w - 2.0 * t.space.lg);
    let card = dialog("new-todo", "dialog", "New todo", t.em(ems::TODO_SHEET).min(most), |w| w.todos_mut().drop_new(), t)
        .shrink()
        .min_h(size::ZERO)
        .padding(size::ZERO)
        .gap(size::ZERO)
        .accepts_files(|_| true)
        .on_drop_files(|w: &mut WindowShell, paths: &[std::path::PathBuf], _tx: &mut Tx| w.todos_mut().attach_files(paths.to_vec()))
        .child(typed(new, t))
        .child(hairline(t))
        .child(foot);
    // Its top stands on the headers' lower edge, so it grows downward; a window too short for it takes that room back.
    let over = el().h((t.header_h - t.space.lg).max(size::ZERO)).shrink();
    col()
        .key("new-todo-scrim")
        .absolute(size::ZERO, size::ZERO)
        .w_full()
        .h_full()
        .padding(t.space.lg)
        .items_center()
        .fill(t.p.scrim_faint)
        .child(over)
        .child(card)
}

/// The two fields with no box, and under them the files it takes along and what stands in its way.
fn typed(new: &NewTodo, t: &Theme) -> El {
    let title = input(&new.title, t.font.t.heading[1], NEW_TITLE, "Title", "What needs doing?", t)
        .placeholder("What needs doing?", t.p.muted)
        .on_edit(|w: &mut WindowShell| w.todos_mut().new_field(true))
        .on_input_change(|w: &mut WindowShell, tx: &mut Tx| {
            w.todos_mut().new_edited();
            tx.request_poll();
        })
        .on_input_paste(|w: &mut WindowShell, content, _tx: &mut Tx| w.todos_mut().attach_pasted(content))
        .on_submit(|w: &mut WindowShell, _tx: &mut Tx| w.todos_mut().create(false));
    let body = input(&new.body, t.font.t.prose, NEW_BODY, "Details", "Add details, or paste a file", t)
        .placeholder("Add details, or paste a file", t.p.muted)
        .on_edit(|w: &mut WindowShell| w.todos_mut().new_field(false))
        .on_input_change(|w: &mut WindowShell, tx: &mut Tx| {
            w.todos_mut().new_edited();
            tx.request_poll();
        })
        .on_input_paste(|w: &mut WindowShell, content, _tx: &mut Tx| w.todos_mut().attach_pasted(content))
        .on_submit(|w: &mut WindowShell, _tx: &mut Tx| w.todos_mut().new_field(false).insert("\n"));
    let line = |key: &str, says: String| text(says).key(key).w_full().wrap_anywhere().font(t.font.control);
    let error = new.error.as_ref().map(|why| line("new-error", why.clone()).role("alert").color(t.p.danger));
    let dropping = new.dropping.then(|| line("new-dropping", "Press esc again to drop it".to_owned()).role("alert").color(t.p.warning));
    let under = (!new.files.is_empty() || error.is_some() || dropping.is_some())
        .then(|| col().w_full().px(t.space.sm).pt(t.space.sm).gap(t.space.xs).children(files(new, t)).children(error).children(dropping));
    col()
        .w_full()
        .shrink()
        .min_h(size::ZERO)
        .px(t.space.lg - t.space.sm)
        .py(t.space.lg)
        // Each growing field's scroller has the same key, so each stands in an element of its own.
        .child(col().key("new-title-box").w_full().child(padded_scrolling(auto_grow(title, 1, TODO_LINES.0), t)))
        .child(col().key("new-body-box").w_full().child(padded_scrolling(auto_grow(body, 2, NOTE_LINES.1), t)))
        .children(under)
}

fn files(new: &NewTodo, t: &Theme) -> Vec<El> {
    let line = |(at, (name, _)): (usize, &(String, Vec<u8>))| {
        let drop = tool("remove", &format!("Leave out {name}"), &CLOSE, t)
            .size(size::MORE, size::MORE)
            .on_press(move |w: &mut WindowShell| w.todos_mut().leave_out(at));
        let says = text(name.clone()).key("name").shrink().truncate().font(t.font.control).color(t.p.text);
        let mark = glyph(&PAPERCLIP, size::META_ICON).color(t.p.muted);
        row().key(format!("new-file-{at}")).w_full().gap(t.space.xs).center_y().child(mark).child(says).child(drop)
    };
    new.files.iter().enumerate().map(line).collect()
}

/// Where it goes, its tags and files, wrapping where one line does not hold them.
fn goes(s: &TodosState, new: &NewTodo, t: &Theme) -> El {
    let to = match &new.scope {
        TodoScope::All => "Choose where it goes".to_owned(),
        scope => scope_name(scope, s.projects()),
    };
    let scope = button(row().key("new-scope").label("Choose where it goes").h(size::TOOL).px(t.space.sm).gap(t.space.xs).center_y())
        .shrink()
        .min_w(size::ZERO)
        .radius(radii::CONTROL)
        .fill(t.p.highlight)
        .hover_fill(t.p.border)
        .on_press(|w: &mut WindowShell| w.todos_mut().open_picker(Purpose::File))
        .child(text(to).key("value").shrink().truncate().font(t.font.control_strong).color(t.p.text))
        .child(glyph(&CHEVRON_DOWN, size::META_ICON).color(t.p.highlight_muted));
    let tags = new.tags.iter().map(|tag| {
        let gone = tag.clone();
        let remove = button(row().key("remove").label(format!("Remove #{tag}")).size(size::CHIP_CLOSE, size::CHIP_CLOSE).center())
            .preserve_focus_on_press(true)
            .radius(radii::PILL)
            .hover_fill(t.p.hover)
            .on_press(move |w: &mut WindowShell| w.todos_mut().untag_new(&gone))
            .child(glyph(&CLOSE, size::CHIP_CLOSE_ICON).color(t.p.tag_ink(t.p.tag("", tag))));
        let says = text(format!("#{tag}")).key("name").shrink().truncate().font(t.font.caption).color(t.p.tag_ink(t.p.tag("", tag)));
        chip_shell(format!("tag:{tag}"), tag, "", t).shrink().min_w(size::ZERO).child(says).child(remove)
    });
    let add = button(row().key("new-tags-add").label("Add tags").h(size::TOOL).px(t.space.xs).gap(t.space.xs).center_y())
        .radius(radii::CONTROL)
        .hover_fill(t.p.hover)
        .on_press(|w: &mut WindowShell| w.todos_mut().open_menu(MenuKind::NewTags))
        .child(glyph(&PLUS, size::META_ICON).color(t.p.muted))
        .child(text("Tag").key("value").font(t.font.control).color(t.p.muted));
    let attach = tool("new-attach", "Attach files", &PAPERCLIP, t)
        .help("Attach files")
        .on_press(|w: &mut WindowShell, tx: &mut Tx| w.todos_mut().pick_files(tx));
    let line = row().grow(size::FILL).min_w(size::ZERO).flex_wrap().gap(t.space.sm).center_y();
    let line = line.child(scope).children(tags).child(row().key("new-tags").center_y().child(add)).child(attach);
    if new.saving() { line.opacity(opacity::DISABLED_SOFT) } else { line }
}

/// `Create todo ⌘↵`, or while the store is at it, that it is.
fn create(new: &NewTodo, t: &Theme) -> El {
    if new.saving() {
        let says = text("Adding…").key("new-adding").role("status").font(t.font.control).color(t.p.muted);
        return row().h(size::TOOL).center_y().child(says);
    }
    primary("new-create", "Create todo (⌘↵)", None, "Create todo", Some("⌘↵"), t)
        .help("⇧⌘↵ creates it and starts another")
        .on_press(|w: &mut WindowShell| w.todos_mut().create(false))
}
