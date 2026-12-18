//! A new session's start screen: the pane split in two halves around the dock, so the box sits in the middle; over it
//! `New session in <project>` with the folder and its git branch, under it the folder's latest sessions, each opening
//! on a press. The first send moves the box to the bottom under the live transcript.

use ccm_domain::SessionId;
use rune::{El, col, row, text};

use super::dock;
use crate::state::State;
use crate::state::chat::Start;
use crate::tokens::glyphs::chat::GIT_BRANCH;
use crate::tokens::glyphs::{FOLDER, SERVER};
use crate::tokens::{Theme, radii, size};
use crate::views::parts::{button, glyph, hard_scrolling};

/// The start screen while the shown session waits for its first prompt.
pub fn start(s: &State, t: &Theme) -> Option<El> {
    let facts = s.chat_start()?;
    let top = col()
        .key("start-top")
        .w_full()
        .grow(size::FILL)
        .min_h(size::ZERO)
        .clip_rounded(size::ZERO)
        .justify_end()
        .items_center()
        .py(t.space.lg);
    // The recent rows scroll in their half when the pane is short (`overflow-y-auto`), so each stays in reach.
    let bottom = col().key("start-bottom").w_full().items_center().children(recent(&facts.recent, t).map(|r| column(r, t)));
    let bottom = hard_scrolling(bottom, t).w_full().grow(size::FILL).min_h(size::ZERO);
    let screen = col()
        .key("start-screen")
        .w_full()
        .grow(size::FILL)
        .min_h(size::ZERO)
        .child(top.child(column(heading(&facts, t), t)))
        .children(dock(s, false, t))
        .child(bottom);
    Some(screen)
}

/// `el` in the reading column, its text inset past the box's border and padding (`chat-col px-5`).
fn column(el: El, t: &Theme) -> El {
    let el = el.w_full().px(t.space.lg + t.space.xs);
    match t.reading_w {
        Some(w) => el.max_w(w),
        None => el,
    }
}

fn heading(f: &Start, t: &Theme) -> El {
    let p = t.p;
    let title = row()
        .key("start-title")
        .w_full()
        .child(text("New session in ").key("start-lead").font(t.chat_title()).color(p.text))
        .child(text(f.project.clone()).key("start-project").shrink().truncate().font(t.chat_title()).color(p.accent));
    let fact = |key: &str, icon, says: &str, ink| {
        row()
            .key(key)
            .shrink()
            .min_w(size::ZERO)
            .gap(t.space.xs)
            .center_y()
            .child(glyph(icon, size::META_ICON).color(ink))
            .child(text(says.to_owned()).key("value").shrink().truncate().font(t.font.mono_control).color(ink))
    };
    let mut facts = row().key("start-facts").w_full().flex_wrap().gap(t.space.md).pt(t.space.xs).center_y();
    facts = facts.children(f.machine.as_deref().map(|m| fact("start-machine", &SERVER, m, p.muted)));
    facts = facts.child(fact("start-folder", &FOLDER, &f.folder, p.muted));
    facts = facts.children(f.branch.as_deref().map(|b| fact("start-branch", &GIT_BRANCH, b, p.accent)));
    col().key("start-facts-col").pb(t.space.md).child(title).child(facts)
}

/// `Recent in this folder` and a row per session, its name and how long ago it last moved.
fn recent(rows: &[(SessionId, String, String)], t: &Theme) -> Option<El> {
    if rows.is_empty() {
        return None;
    }
    let p = t.p;
    let items = rows.iter().map(|(id, name, ago)| {
        let open = id.clone();
        button(row().key(format!("recent:{id}")).label(name.clone()).w_full().gap(t.space.md).px(t.space.xs).py(t.space.xs).center_y())
            .radius(radii::CONTROL)
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| s.open_recent(&open))
            .child(text(name.clone()).key("recent-name").grow(size::FILL).min_w(size::ZERO).truncate().font(t.font.t.bubble).color(p.text))
            .child(text(ago.clone()).key("recent-ago").font(t.font.t.meta).color(p.muted))
    });
    let label = text("Recent in this folder").key("recent-label").font(t.font.t.meta).color(p.muted);
    Some(col().key("start-recent").pt(t.space.md).child(row().px(t.space.xs).pb(t.space.xs).child(label)).children(items))
}
