//! One todo's row, the same in a Todos window's list, the session header's popover and the archive card: the ring that
//! finishes it and says how it stands, its title at full strength on up to two lines, and one quiet line of only what is
//! true of it.

use crate::WindowShell;
use ccm_domain::backend::todos::TodoItem;
use rune::{El, TextStyle, col, el, row, text};

use super::super::parts::{button, dot, glyph};
use crate::list::todos::{Actor, ClaimSays};
use crate::tokens::glyphs::chat::PAPERCLIP;
use crate::tokens::glyphs::{CHECK_HEAVY, NOTE, Status};
use crate::tokens::{TODO_ROW_TAGS, Theme, Tone, radii, size};

/// A claim's session, and a parent's title, shrink this many times faster than what they stand beside.
const SESSION_GIVES_WAY: f32 = 1000.0;

/// How an open todo stands, as its ring draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views) enum Ring {
    Open,
    /// It waits for another: dashed.
    Blocked,
    /// Someone has it: a dot inside, in the session's colour while that works or waits.
    Held(Option<Status>),
    Done,
}

impl Ring {
    pub(in crate::views) fn of(item: &TodoItem, status: Option<Status>) -> Ring {
        match () {
            () if item.done_at_ms.is_some() => Ring::Done,
            () if item.claimed_by.is_some() => Ring::Held(status),
            () if !item.unmet_blockers.is_empty() => Ring::Blocked,
            () => Ring::Open,
        }
    }
}

/// `ring` drawn with nothing to press.
pub(in crate::views) fn ring(ring: Ring, t: &Theme) -> El {
    if ring == Ring::Done {
        return done_mark(t);
    }
    let shape = row().key("ring").size(size::CHECKBOX, size::CHECKBOX).center().radius(radii::PILL);
    let shape = shape.border(size::TODO_RING, t.p.muted).group_border(t.p.accent);
    match ring {
        Ring::Open | Ring::Done => shape,
        Ring::Blocked => shape.border_dash(size::DASH.0, size::DASH.1),
        Ring::Held(status) => {
            let ink = status.and_then(|s| s.color(t.p)).unwrap_or(t.p.muted);
            shape.child(el().key("held").size(size::TODO_RING_DOT, size::TODO_RING_DOT).radius(radii::PILL).fill(ink))
        }
    }
}

/// The ring that marks a todo done, or a done one open again, its line box `font`'s so it stands on the title's first line; its press area reaches
/// past it.
pub(in crate::views) fn tick(
    id: &str,
    title: &str,
    font: TextStyle,
    at: Ring,
    press: impl Fn(&mut WindowShell) + 'static,
    t: &Theme,
) -> El {
    let done = at == Ring::Done;
    let (does, help) = if done { ("Reopen", "Reopen (X)") } else { ("Mark done", "Mark done (X)") };
    let shape = row().key(format!("tick:{id}")).label(format!("{does}: {title}")).help(help).radius(radii::PILL);
    let shape = shape.size(size::CHECKBOX + 2.0 * t.space.xs, font.line_px()).mx(-t.space.xs).center().hover_group();
    let shape = button(shape).role("checkbox").checked(done).preserve_focus_on_press(true);
    shape.on_press(press).child(ring(at, t))
}

/// The filled mark of a finished todo.
pub(in crate::views) fn done_mark(t: &Theme) -> El {
    let shape = row().key("done-mark").size(size::CHECKBOX, size::CHECKBOX).center().radius(radii::PILL).fill(t.p.assistant);
    shape.child(glyph(&CHECK_HEAVY, size::TODO_RING_CHECK).color(t.p.bg))
}

/// A finished todo's mark in a ring's place, which takes no press.
pub(in crate::views) fn ticked(font: TextStyle, t: &Theme) -> El {
    row().key("ticked").size(size::CHECKBOX, font.line_px()).center().child(done_mark(t))
}

/// A quiet glyph in a ring's place, which takes no press either: how a todo was dealt with.
pub(in crate::views) fn plain_mark(i: &'static rune::Icon, font: TextStyle, lit: bool, t: &Theme) -> El {
    row().key("dealt").size(size::CHECKBOX, font.line_px()).center().child(glyph(i, size::META_ICON).color(t.p.muted_on(lit)))
}

/// Who has it, in `tone`, the session after the workspace; with `live`, behind a dot while the session works or waits.
/// `lit` is whether the row is selected.
pub(in crate::views) fn claim(says: &ClaimSays, live: bool, tone: Tone, lit: bool, font: TextStyle, t: &Theme) -> El {
    let status = says.status.filter(|_| live).map(|s| dot(s, size::ROW_DOT, t));
    let after = says.ended.map(str::to_owned).or_else(|| says.session.clone());
    named(status, says.workspace.clone(), after, tone, lit, font, t).key("claim")
}

/// Who finished it.
pub(in crate::views) fn by(actor: &Actor, lit: bool, font: TextStyle, t: &Theme) -> El {
    named(None, actor.lead.clone(), actor.session.clone(), Tone::Muted, lit, font, t).key("by")
}

fn named(live: Option<El>, lead: String, rest: Option<String>, tone: Tone, lit: bool, font: TextStyle, t: &Theme) -> El {
    let dim = t.p.muted_on(lit);
    let ink = if tone == Tone::Muted { dim } else { t.p.tone(tone) };
    let lead = text(lead).key("workspace").shrink().truncate().font(font).color(ink);
    let rest = rest.map(|rest| {
        text(format!("· {rest}")).key("session").shrink_by(SESSION_GIVES_WAY).min_w(t.min_text_w()).truncate().font(font).color(dim)
    });
    row().shrink().min_w(size::ZERO).gap(t.space.xs).center_y().children(live).child(lead).children(rest)
}

fn counted(key: &str, i: &'static rune::Icon, n: usize, lit: bool, t: &Theme) -> Option<El> {
    let ink = t.p.muted_on(lit);
    let says = text(n.to_string()).key("count").font(t.font.detail).color(ink);
    (n > 0).then(|| row().key(key).gap(t.space.xxs).center_y().child(glyph(i, size::META_ICON).color(ink)).child(says))
}

/// The parent of a todo whose row does not stand under it.
pub(in crate::views) fn under(parent: &TodoItem, lit: bool, t: &Theme) -> El {
    let says = text(format!("↳ {}", parent.title)).key("parent").help(format!("Part of: {}", parent.title));
    says.shrink_by(SESSION_GIVES_WAY).min_w(t.min_text_w()).truncate().font(t.font.detail).color(t.p.muted_on(lit))
}

/// What is true of `item` on one quiet line after `leads`, its parent and who has it: that it waits, its tags, and how
/// many notes and files it has. None when nothing is. `waits_for` names what it waits for in the tooltip, `lit` is
/// whether the row is selected.
pub(in crate::views) fn facts(item: &TodoItem, leads: [Option<El>; 2], waits_for: Option<String>, lit: bool, t: &Theme) -> Option<El> {
    let ink = t.p.muted_on(lit);
    let says = |key: &str, says: String| text(says).key(key).font(t.font.detail).color(ink);
    let blocked = item.done_at_ms.is_none() && !item.unmet_blockers.is_empty();
    let waits = blocked.then(|| {
        let blocked = says("blocked", "Blocked".to_owned());
        match waits_for {
            Some(on) => blocked.help(format!("Waits for: {on}")),
            None => blocked,
        }
    });
    // What stands before the tags takes the room of one.
    let room = TODO_ROW_TAGS - usize::from(leads.iter().any(Option::is_some) || blocked);
    let mut tags: Vec<String> = item.tags.iter().take(room).map(|tag| format!("#{tag}")).collect();
    if item.tags.len() > room {
        tags.push(format!("+{}", item.tags.len() - room));
    }
    let tags = (!tags.is_empty()).then(|| says("tags", tags.join(" ")).shrink().truncate().min_w(t.min_text_w()));
    let notes = counted("notes", &NOTE, item.notes.len(), lit, t);
    let files = counted("files", &PAPERCLIP, item.attachments.len(), lit, t);
    let facts: Vec<El> = leads.into_iter().chain([waits, tags, notes, files]).flatten().collect();
    let line = facts.into_iter().enumerate().flat_map(|(at, fact)| {
        let between = (at > 0).then(|| says(&format!("dot-{at}"), "·".to_owned()));
        between.into_iter().chain([fact])
    });
    let line: Vec<El> = line.collect();
    (!line.is_empty()).then(|| row().key("facts").w_full().gap(t.space.xs).center_y().children(line))
}

/// The ring, then the title over its facts, then what ends the row.
pub(in crate::views) fn laid(ring: El, title: El, facts: Option<El>, end: Option<El>, t: &Theme) -> El {
    let words = col().key("words").grow(size::FILL).min_w(size::ZERO).gap(t.space.xxs).child(title).children(facts);
    row().w_full().gap(t.space.md - t.space.xxs).items_start().child(ring).child(words).children(end)
}
