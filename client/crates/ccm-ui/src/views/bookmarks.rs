//! The Bookmarks tab (⌘2), under an Open-style header ("N bookmarks in M
//! sessions" over a hairline): each listed session's name with its mark, project and bookmark count, then a bordered
//! card per bookmark with the ⚑, a one-line preview and its time. A click opens the session at that message here; the
//! pane stays, and the opened card and a card under the pointer or keyboard focus draw their border in the accent.

use crate::WindowShell;
use ccm_domain::SessionRow;
use rune::{Direction, El, col, el, row, text};

use super::parts::{button, giving_way, hairline, mono_provider, name_text, scrolling};
use crate::search::calendar::stamp;
use crate::state::{Preview, State};
use crate::tokens::{Theme, Tone, radii, size};

pub(super) fn pane(s: &State, t: &Theme) -> El {
    let groups: Vec<(&SessionRow, &[String])> = s.data().bookmarked().collect();
    let marks: usize = groups.iter().map(|(_, b)| b.len()).sum();
    let summary = match (marks, groups.len()) {
        (0, _) => "No bookmarks yet".to_owned(),
        (1, _) => "1 bookmark in 1 session".to_owned(),
        (n, 1) => format!("{n} bookmarks in 1 session"),
        (n, m) => format!("{n} bookmarks in {m} sessions"),
    };
    let head = row()
        .key("bookmarks-head")
        .w_full()
        .px(t.space.md)
        .py(t.space.sm)
        .center_y()
        .child(text(summary).key("bookmarks-summary").font(t.font.control).color(t.p.muted));
    let pane = col().child(head).child(hairline(t));
    if groups.is_empty() {
        let hint = "Bookmark a message from its menu to find it here.";
        let empty = text(hint).key("bookmarks-empty").wrap().w_full().font(t.font.control).color(t.p.muted);
        return pane.child(col().w_full().padding(t.space.sm).child(empty));
    }
    let list = col()
        .key("bookmark-list")
        .role("list")
        .w_full()
        .padding(t.space.sm)
        .gap(t.space.md)
        .children(groups.into_iter().map(|(r, marks)| group(s, r, marks, t)));
    let scroller = col().w_full().grow(size::FILL).min_h(size::ZERO).child(list);
    pane.child(scrolling(scroller, t))
}

/// The session's name, then its mark, project and bookmark count, over its bookmarks' cards.
fn group(s: &State, r: &SessionRow, marks: &[String], t: &Theme) -> El {
    let project = s.project_name(r);
    let side = row()
        .gap(t.space.xs)
        .center_y()
        .child(mono_provider(r.provider, Tone::Muted, t))
        .child(
            giving_way(text(project.clone()), &project, t).key("project").max_w(size::PROJECT_MAX_W).font(t.font.control).color(t.p.muted),
        )
        .child(text(format!("· {}", marks.len())).key("count").font(t.font.control).color(t.p.muted));
    let header = row()
        .w_full()
        .gap(t.space.sm)
        .center_y()
        .child(name_text(s.data().name_of(&r.id), "name", t.font.control_strong).color(t.p.text))
        .child(side);
    let cards = marks.iter().map(|m| card(s, r, m, t));
    col().key(format!("bookmarks:{}", r.id)).w_full().gap(t.space.xs).child(header).children(cards)
}

fn card(s: &State, r: &SessionRow, message: &str, t: &Theme) -> El {
    let (role, when, snippet, tone) = match s.data().preview(&r.id, message) {
        Some(Preview::Ready(p)) => {
            let when = p.at_ms.and_then(|ms| s.local_time(ms)).map(stamp).unwrap_or_default();
            (role_name(p.role.as_deref()), when, p.text.clone(), t.p.text)
        }
        Some(Preview::Missing) => ("Message", String::new(), "This message is no longer in the session.".to_owned(), t.p.muted),
        Some(Preview::Failed) => ("Message", String::new(), "Could not load this message.".to_owned(), t.p.danger),
        None if !s.data().connected(&r.machine) => {
            let says = format!("{} is not connected.", s.data().label_of(&r.machine));
            ("Message", String::new(), says, t.p.muted)
        }
        Some(Preview::Asked) | None => ("Message", String::new(), "Loading…".to_owned(), t.p.muted),
    };
    let opened = s.scroll_target() == Some((&r.id, message));
    let (session, at) = (r.id.clone(), message.to_owned());
    let card = row()
        .key(format!("bookmark:{message}"))
        .label(format!("{role}: {snippet}"))
        .w_full()
        .px(t.space.sm)
        .py(t.space.xs)
        .gap(t.space.sm)
        .center_y()
        .radius(radii::CONTROL)
        .fill(t.p.bg)
        .border(size::BORDER, if opened { t.p.accent } else { t.p.border })
        .hover_border(t.p.accent)
        .focus_border(t.p.accent);
    button(card)
        .role("listitem")
        .on_press(move |s: &mut WindowShell| s.session_mut().open_at(&session, at.clone()))
        .child(text("⚑").font(t.font.control).color(t.p.accent))
        .child(text(snippet).key("snippet").dir(Direction::Auto).shrink().truncate().font(t.font.control).color(tone))
        .child(el().grow(size::FILL))
        .child(text(when).key("time").font(t.font.control).color(t.p.muted))
}

/// What a message's role reads as in a card's label.
fn role_name(role: Option<&str>) -> &'static str {
    match role {
        Some("user") => "You",
        Some("assistant") => "Assistant",
        _ => "Message",
    }
}
