//! Global find's results: the count, then each hit as a bordered card (its
//! role in the role's colour, "· Oct 20, 07:19 PM", ×N at the right when the message holds the term more than once,
//! and its snippet of up to three excerpts with every match filled) under a "# name … mark project" header wherever
//! the session changes, and Load more past a full page. A card's click opens its session at the message; the opened
//! card and a card under the pointer or keyboard focus draw their border in the accent.

use crate::WindowShell;
use std::borrow::Cow;

use ccm_domain::backend::find::FindHit;
use rune::{Direction, El, Span, col, el, rich, row, text};

use super::super::parts::{button, chip, glyph, mono_provider, name_text, scrolling, side_project};
use crate::search::calendar::stamp;
use crate::state::{ResultRow, State};
use crate::tokens::glyphs::ARCHIVE;
use crate::tokens::motion::STILL_GROWTH;
use crate::tokens::{SNIPPET_LINES, Theme, Tone, radii, size};

/// The results under the hairline, or `None` before any query ran.
pub(super) fn results(s: &State, t: &Theme) -> Option<El> {
    let f = &s.find;
    let n = f.hits().len();
    let count = match (f.pending(), f.submitted()) {
        (Some(0), _) => "Searching…".to_owned(),
        (_, None) => return None,
        (_, Some(_)) if n == 0 => "No messages match".to_owned(),
        _ => format!("{n}{} {}", if f.truncated() { "+" } else { "" }, if n == 1 { "result" } else { "results" }),
    };
    let theme = *t;
    let rows = col()
        .key("find-rows")
        .w_full()
        .growth(STILL_GROWTH)
        .virtual_rows(
            f.rows().len(),
            size::HIT_ESTIMATE,
            |s: &WindowShell, at| s.session().find.rows().get(at).map_or(Cow::Borrowed(""), |r| Cow::Owned(row_key(*r))),
            move |s: &WindowShell, at| s.session().find.rows().get(at).map_or_else(el, |r| result_row(s.session(), *r, &theme)),
        )
        .virtual_rows_version(f.version());
    let list = scrolling(col().key("find-results").role("list").w_full().grow(size::FILL).min_h(size::ZERO).child(rows), t);
    let mut out = col()
        .key("find-found")
        .w_full()
        .grow(size::FILL)
        .min_h(size::ZERO)
        .padding(t.space.sm)
        .gap(t.space.xs)
        .child(text(count).key("find-count").font(t.font.caption).color(t.p.muted))
        .child(list);
    if f.truncated() {
        out = out.child(load_more(f.pending().is_some(), t));
    }
    Some(out)
}

/// The full-width Load more under the cards.
fn load_more(loading: bool, t: &Theme) -> El {
    let says = if loading { "Loading…" } else { "Load more" };
    let line = row()
        .key("find-load-more")
        .label("Load more results")
        .w_full()
        .py(t.space.xs + t.space.xxs)
        .center()
        .radius(radii::MEDIUM)
        .border(size::BORDER, t.p.border)
        .hover_border(t.p.accent);
    button(line).on_press(|w: &mut WindowShell| w.session_mut().load_more()).child(text(says).font(t.font.control).color(t.p.muted))
}

fn row_key(r: ResultRow) -> String {
    match r {
        ResultRow::Session(at) => format!("hit-session:{at}"),
        ResultRow::Hit(at) => format!("hit:{at}"),
    }
}

fn result_row(s: &State, r: ResultRow, t: &Theme) -> El {
    let at = match r {
        ResultRow::Session(at) | ResultRow::Hit(at) => at,
    };
    let Some(hit) = s.find.hits().get(at) else { return el() };
    match r {
        // A later session's header sits further from the card above it than the cards of one session do.
        ResultRow::Session(_) => {
            let top = if at == 0 { t.space.md } else { t.space.sm };
            session_header(s, hit, t).key(row_key(r)).pt(top)
        }
        // A virtual row's own margin is not part of its measured height, so the gap under a card is its row's padding.
        ResultRow::Hit(_) => col().w_full().pb(t.space.md).child(card(s, at, hit, t)),
    }
}

/// "# name" on the left and the session's mark and project on the right, the session's tags wrapping under its name.
fn session_header(s: &State, hit: &FindHit, t: &Theme) -> El {
    let data = s.data();
    let hash = text("#").font(t.font.control).color(t.p.muted);
    let name = name_text(data.name_of(&hit.session), "name", t.font.control_bold).color(t.p.text);
    let mut title = col().grow(size::FILL).min_w(size::ZERO).gap(t.space.xs).child(row().w_full().child(name));
    let header = row().w_full().pb(t.space.xs).gap(t.space.xs + t.space.xxs);
    let Some(r) = data.row(&hit.session) else { return header.child(hash).child(title) };
    if s.workers.graph().is_attached(&r.id) {
        let owner = format!("worker of {}", s.worker_name(&s.row_for(&r.id)));
        title = title.child(name_text(owner, "worker-of", t.font.caption).color(t.p.muted));
    }
    // A worker hides with the session it works for.
    if data.row(&s.row_for(&r.id)).is_some_and(|owner| s.is_archived(owner)) {
        let mark = row().key("hit-archived").gap(t.space.xs).center_y().child(glyph(&ARCHIVE, size::META_ICON).color(t.p.muted));
        title = title.child(mark.child(text("Archived").font(t.font.caption).color(t.p.muted)));
    }
    if let Some(meta) = data.meta.sessions.get(r.id.as_str()).filter(|m| !m.tags.is_empty()) {
        let chips = meta.tags.iter().map(|tag| chip(tag, data.tag_color(tag), t));
        title = title.child(row().key("tags").w_full().flex_wrap().gap(t.space.xs).children(chips));
    }
    let side = row()
        .self_start()
        .gap(t.space.xs)
        .center_y()
        .child(mono_provider(r.provider, Tone::Muted, t))
        .child(side_project(&s.project_name(r), t));
    header.child(hash).child(title).child(side)
}

fn card(s: &State, at: usize, hit: &FindHit, t: &Theme) -> El {
    let role = text(hit.role.clone()).key("role").font(t.font.control_strong).color(t.p.role(&hit.role));
    let when = hit.at_ms.and_then(|ms| s.local_time(ms)).map(|at| format!("· {}", stamp(at))).unwrap_or_default();
    let opened = s.scroll_target() == Some((&hit.session, hit.message_uuid.as_str()));
    let mut facts = row()
        .w_full()
        .gap(t.space.xs + t.space.xxs)
        .center_y()
        .child(role)
        .child(text(when).key("time").shrink().truncate().font(t.font.control).color(t.p.muted));
    if hit.match_count > 1 {
        let n = hit.match_count;
        let badge =
            text(format!("×{n}")).key("occurrences").label(format!("{n} matches in this message")).font(t.font.control).color(t.p.muted);
        facts = facts.child(el().grow(size::FILL)).child(badge);
    }
    let edge = if opened { t.p.accent } else { t.p.border };
    let card = col()
        .key(format!("hit:{at}"))
        .label(format!("{}: {}", hit.role, hit.snippet))
        .w_full()
        .px(t.space.md)
        .py(t.space.sm)
        .gap(t.space.xs)
        .radius(radii::MEDIUM)
        .fill(t.p.bg)
        .border(size::BORDER, edge)
        .hover_border(t.p.accent)
        .focus_border(t.p.accent);
    button(card).role("listitem").on_press(move |s: &mut WindowShell| s.session_mut().open_hit(at)).child(facts).child(snippet(hit, t))
}

/// The snippet with every matched range filled that lies on its character boundaries.
fn snippet(hit: &FindHit, t: &Theme) -> El {
    let text_ = &hit.snippet;
    let fits = |&&(from, to): &&(u32, u32)| text_.get(from as usize..to as usize).is_some_and(|m| !m.is_empty());
    let spans = hit.ranges.iter().filter(fits).map(|&(from, to)| Span::new(from as usize, to as usize).bg(t.p.match_bg, size::MATCH_PAD));
    let spans = spans.collect();
    rich(text_.clone(), spans).key("snippet").dir(Direction::Auto).w_full().max_lines(SNIPPET_LINES).font(t.font.item).color(t.p.text)
}
