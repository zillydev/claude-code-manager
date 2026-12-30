//! Tags…: the session's tags as chips, each with an × that stays whole however long its name (the name truncates,
//! never the ×); a field whose Return adds what it holds or the highlighted suggestion; and the registered tags it
//! suggests, archived ones on request. Presses on the chips keep the field focused.

use crate::WindowShell;
use ccm_domain::backend::meta::TagDef;
use rune::{El, Tx, col, el, row, text};

use super::super::parts::{self, button, chip_shell, filled_button, glyph, name_text, scrolling};
use super::editors::draft;
use crate::state::State;
use crate::state::editors::on_tag_key;
use crate::tokens::glyphs::CLOSE;
use crate::tokens::{Theme, Tone, radii, size};

pub(super) fn body(s: &State, t: &Theme) -> El {
    let on = s.editor_tags();
    let mut chips = row().key("editor-tags").w_full().flex_wrap().gap(t.space.xxs).preserve_focus_on_press(true);
    chips = if on.is_empty() {
        chips.child(text("No tags yet").key("no-tags").font(t.font.control).color(t.p.muted))
    } else {
        chips.children(on.iter().map(|name| removable(name, s.data().tag_color(name), t)))
    };
    let field = draft(parts::field(&s.editing.draft, t.font.control, "tag-field", "Add a tag", "Add a tag (Return creates a new one)", t))
        .on_submit(|s: &mut WindowShell, _tx: &mut Tx| s.session_mut().add_typed_tag())
        .on_input_key(|w: &mut WindowShell, ev, tx| on_tag_key(w.session_mut(), ev, tx))
        .on_input_change(|s: &mut WindowShell, _tx: &mut Tx| s.session_mut().tag_query_changed());
    let done = filled_button("tags-done", "Done", Tone::Accent, t).on_press(|w: &mut WindowShell| w.session_mut().close_editor());
    let foot = row().w_full().center_y().gap(t.space.sm).children(archived_toggle(s, t)).child(el().grow(size::FILL)).child(done);
    col().w_full().gap(t.space.sm).child(chips).child(field).children(suggestions(s, t)).child(foot)
}

/// A tag on the session: its name in its colour, then the × that takes it off.
fn removable(name: &str, stored: &str, t: &Theme) -> El {
    let c = t.p.tag_ink(t.p.tag(stored, name));
    let tag = name.to_owned();
    let remove = button(
        row().key("remove").label(format!("Remove tag {name}")).size(size::CHIP_CLOSE, size::CHIP_CLOSE).center().radius(radii::PILL),
    )
    .hover_fill(t.p.hover)
    .on_press(move |s: &mut WindowShell| s.session_mut().remove_tag(&tag))
    .child(glyph(&CLOSE, size::CHIP_CLOSE_ICON).color(c));
    chip_shell(format!("chip:{name}"), name, stored, t)
        .shrink()
        .min_w(size::ZERO)
        .pr(t.space.xxs)
        .child(name_text(name, "name", t.font.caption).color(c))
        .child(remove)
}

/// The registered tags the field suggests, the highlighted one ringed; none when nothing matches.
fn suggestions(s: &State, t: &Theme) -> Option<El> {
    let shown = s.tag_suggestions();
    if shown.is_empty() {
        return None;
    }
    let chips = shown.into_iter().enumerate().map(|(at, tag)| suggestion(tag, s.editing.highlight == Some(at), t));
    let list = row().w_full().flex_wrap().gap(t.space.xxs).children(chips);
    let scroll = col()
        .key("tag-suggestions")
        .role("listbox")
        .label("Suggested tags")
        .w_full()
        .max_h(size::SUGGESTIONS_MAX_H)
        .preserve_focus_on_press(true)
        .child(list);
    Some(scrolling(scroll, t))
}

fn suggestion(tag: &TagDef, highlighted: bool, t: &Theme) -> El {
    let c = t.p.tag_ink(t.p.tag(&tag.color, &tag.name));
    let name = tag.name.clone();
    let shell = chip_shell(format!("suggest:{}", tag.name), &tag.name, &tag.color, t)
        .label(format!("Add tag {}", tag.name))
        .shrink()
        .min_w(size::ZERO);
    let chip = button(if highlighted { shell.border(size::BORDER, t.p.accent) } else { shell })
        .role("option")
        .checked(highlighted)
        .on_press(move |s: &mut WindowShell| s.session_mut().add_tag(&name))
        .child(name_text(tag.name.clone(), "name", t.font.caption).color(c));
    if tag.archived { chip.child(text("archived").font(t.font.caption).color(t.p.muted)) } else { chip }
}

/// "Show archived" while the registry holds archived tags the session lacks.
fn archived_toggle(s: &State, t: &Theme) -> Option<El> {
    let on = s.editor_tags();
    let hidden = s.data().meta.tags.iter().any(|d| d.archived && !on.contains(&d.name));
    hidden.then(|| {
        let says = if s.editing.show_archived { "Hide archived" } else { "Show archived" };
        button(row().key("editor-archived").label(says).py(t.space.xxs).radius(radii::CONTROL))
            .role("checkbox")
            .checked(s.editing.show_archived)
            .preserve_focus_on_press(true)
            .on_press(|w: &mut WindowShell| w.session_mut().toggle_archived_suggestions())
            .child(text(says).font(t.font.caption).color(t.p.muted))
    })
}
