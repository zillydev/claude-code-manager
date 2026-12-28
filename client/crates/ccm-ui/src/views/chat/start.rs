//! A new session's start screen: the pane split in two halves around the dock, so the box sits in the middle; over it
//! `New session in <project>` with the folder and its git branch, under it the folder's latest sessions, each opening
//! on a press. The project named in the title is a button that picks another. The first send moves the box to the bottom under the live transcript. A new workspace's screen says what
//! its first send makes instead.

use ccm_domain::SessionId;
use rune::{El, Icon, col, row, text};

use super::dock;
use crate::list::registry::{Label, capitalized};
use crate::state::chat::Start;
use crate::state::chat::lazy::LazyStart;
use crate::state::{Menu, State};
use crate::tokens::glyphs::chat::{CHEVRON_DOWN, GIT_BRANCH};
use crate::tokens::glyphs::{FOLDER, SERVER};
use crate::tokens::{Theme, Tone, radii, size};
use crate::views::parts::{button, glyph, hard_scrolling, project_label};

/// The start screen while the shown session waits for its first prompt.
pub fn start(s: &State, t: &Theme) -> Option<El> {
    let facts = s.chat_start()?;
    let rows = facts.recent.iter().map(|(id, name, ago)| (id.clone(), name.clone(), None, ago.clone())).collect();
    Some(screen(s, heading(s, &facts, t), recent("Recent in this folder", rows, t), t))
}

/// The start screen of a workspace its first send makes.
pub fn lazy(s: &State, t: &Theme) -> Option<El> {
    let facts = s.lazy_start_facts()?;
    let rows = facts.recent.iter().map(|(id, name, at, ago)| (id.clone(), name.clone(), Some(at.clone()), ago.clone())).collect();
    Some(screen(s, lazy_heading(s, &facts, t), recent(&format!("Recent in {}", facts.place), rows, t), t))
}

/// `heading` over the dock, `recent` under it.
fn screen(s: &State, heading: El, recent: Option<El>, t: &Theme) -> El {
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
    let bottom = col().key("start-bottom").w_full().items_center().children(recent.map(|r| column(r, t)));
    let bottom = hard_scrolling(bottom, t).w_full().grow(size::FILL).min_h(size::ZERO);
    col()
        .key("start-screen")
        .w_full()
        .grow(size::FILL)
        .min_h(size::ZERO)
        .child(top.child(column(heading, t)))
        .children(dock(s, false, t))
        .child(bottom)
}

/// `el` in the reading column, its text inset past the box's border and padding (`chat-col px-5`).
fn column(el: El, t: &Theme) -> El {
    let el = el.w_full().px(t.space.lg + t.space.xs);
    match t.reading_w {
        Some(w) => el.max_w(w),
        None => el,
    }
}

fn heading(s: &State, f: &Start, t: &Theme) -> El {
    let title = title(s, "New session in ", &f.project, t);
    let mut facts = row().key("start-facts").w_full().flex_wrap().gap(t.space.md).pt(t.space.xs).center_y();
    facts = facts.children(f.machine.as_deref().map(|m| fact("start-machine", &SERVER, m, Tone::Muted, t)));
    facts = facts.child(fact("start-folder", &FOLDER, &f.folder, Tone::Muted, t));
    facts = facts.children(f.branch.as_deref().map(|b| fact("start-branch", &GIT_BRANCH, b, Tone::Accent, t)));
    col().key("start-facts-col").pb(t.space.md).child(title).child(facts)
}

/// `lead`, then the place the session goes: a button with a menu of the others while it can still change.
fn title(s: &State, lead: &str, place: &Label, t: &Theme) -> El {
    let p = t.p;
    let lead = text(lead.to_owned()).key("start-lead").font(t.chat_title()).color(p.text);
    let line = row().key("start-title").w_full().center_y().child(lead);
    let says = project_label(place, "start-project", t.chat_title(), Tone::Accent, t);
    if !s.start_moves() {
        return line.child(says);
    }
    let does = "Start somewhere else";
    let edge = if s.open_menu_kind() == Some(Menu::Place) { p.accent } else { p.border };
    let shape = row().key(Menu::Place.anchor()).label(format!("{}. {does}", place.text())).shrink().min_w(size::ZERO);
    let shape = shape.px(t.space.sm).py(t.space.xxs).gap(t.space.xs).center_y().radius(radii::CONTROL).border(size::BORDER, edge);
    let place = button(shape).preserve_focus_on_press(true).help(does).fill(p.surface).hover_fill(p.hover).focus_border(p.accent);
    let place = place.on_press(|s: &mut State| s.open_menu(Menu::Place));
    line.child(place.child(says).child(glyph(&CHEVRON_DOWN, size::META_ICON).color(p.muted)))
}

/// A fact under the title: its glyph and what it says, in mono.
fn fact(key: &str, icon: &'static Icon, says: &str, tone: Tone, t: &Theme) -> El {
    let ink = t.p.tone(tone);
    row()
        .key(key)
        .shrink()
        .min_w(size::ZERO)
        .gap(t.space.xs)
        .center_y()
        .child(glyph(icon, size::META_ICON).color(ink))
        .child(text(says.to_owned()).key("value").shrink().truncate().font(t.font.mono_control).color(ink))
}

/// The new workspace and where it goes, then what the first send makes: the folder, its type, and the repo opened in it.
fn lazy_heading(s: &State, f: &LazyStart, t: &Theme) -> El {
    let p = t.p;
    let title = title(s, &format!("{} in ", f.name), &Label::plain(f.place.clone()), t);
    let line = || row().w_full().gap(t.space.sm).center_y();
    let later = text("created on first send").key("start-later").px(t.space.sm).py(t.space.xxs).font(t.font.caption).color(p.muted);
    let later = later.radius(radii::PILL).border(size::BORDER, p.muted).border_dash(size::DASH.0, size::DASH.1);
    let mut facts = col().key("start-facts").w_full().gap(t.space.xs).pt(t.space.xs);
    let folder = line().child(fact("start-folder", &FOLDER, &f.folder, Tone::Muted, t)).children(kind_chip(f, t));
    facts = facts.child(folder.children(f.unsent.then_some(later)));
    facts = facts.children(f.repo.as_ref().map(|repo| {
        let says = text("opened on its own branch").key("start-repo-says").shrink().truncate().font(t.font.t.meta).color(p.muted);
        line().child(fact("start-repo", &GIT_BRANCH, repo, Tone::Accent, t)).child(says)
    }));
    col().key("start-facts-col").pb(t.space.md).child(title).child(facts)
}

/// The type the workspace is made as: a button with a menu of the others while there are any to switch to.
fn kind_chip(f: &LazyStart, t: &Theme) -> Option<El> {
    let p = t.p;
    let kind = f.kind.as_ref()?;
    let says = |ink| text(capitalized(kind)).key("value").font(t.font.caption).color(ink);
    let shape = row().key(Menu::Kind.anchor()).px(t.space.sm).py(t.space.xxs).gap(t.space.xs).center_y().radius(radii::PILL);
    let shape = shape.border(size::BORDER, p.border);
    if !f.switches {
        return Some(shape.label(format!("Type: {kind}")).child(says(p.muted)));
    }
    let does = "Change type";
    let chip = button(shape.label(format!("Type: {kind}. {does}"))).preserve_focus_on_press(true).help(does);
    let chip = chip.fill(p.surface).hover_fill(p.hover).focus_border(p.accent).on_press(State::press_kind);
    Some(chip.child(says(p.text)).child(glyph(&CHEVRON_DOWN, size::META_ICON).color(p.muted)))
}

/// `says` over a row per session: its name, the workspace it ran in when the screen spans several, and how long ago it
/// last moved.
fn recent(says: &str, rows: Vec<(SessionId, String, Option<String>, String)>, t: &Theme) -> Option<El> {
    if rows.is_empty() {
        return None;
    }
    let p = t.p;
    let items = rows.into_iter().map(|(id, name, at, ago)| {
        let open = id.clone();
        let quiet = |says: String, key: &str| text(says).key(key).font(t.font.t.meta).color(p.muted);
        button(row().key(format!("recent:{id}")).label(name.clone()).w_full().gap(t.space.md).px(t.space.xs).py(t.space.xs).center_y())
            .radius(radii::CONTROL)
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| s.open_recent(&open))
            .child(text(name).key("recent-name").grow(size::FILL).min_w(size::ZERO).truncate().font(t.font.t.bubble).color(p.text))
            .children(at.map(|at| quiet(at, "recent-workspace").max_w(size::HEADER_PROJECT_MAX_W).truncate()))
            .child(quiet(ago, "recent-ago"))
    });
    let label = text(says.to_owned()).key("recent-label").font(t.font.t.meta).color(p.muted);
    Some(col().key("start-recent").pt(t.space.md).child(row().px(t.space.xs).pb(t.space.xs).child(label)).children(items))
}
