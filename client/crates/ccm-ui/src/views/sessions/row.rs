//! A session's row over a hairline, padded `pl-4 pr-3 py-2`: the status dot
//! in the left padding's gutter (a check while picked), the provider's mark and the project in the accent, an unsent
//! draft mark on unselected sessions whose composer holds a draft, and how long
//! since its last turn; the name (alias, then title, then latest prompt; semibold while unread) `mt-0.5` under it and
//! the latest prompt beneath when it differs, or in its place a regenerated title's state (the name muted while out), the
//! open worker it spawned or how many of its workers a filter found;
//! `mt-0.5` lower the model and effort, the context size, the workers count, the fork count and the note mark; then, `mt-1` apart, the
//! tag chips and where it was forked or copied from, each on a line of its own. The open row is tinted with the accent
//! and edged in it on the left, a picked one tinted more faintly. Names and prompts lay out in their own direction, so
//! a Hebrew or Arabic title never mirrors the row around it. A right-click or the ⋯ a hover reveals over the row's
//! right edge opens the session's actions; the ⋯ takes no width from the row.

use crate::WindowShell;
use ccm_domain::lineage::parent_of;
use ccm_domain::{MachineId, SessionId, SessionRow};
use rune::{El, Tx, col, el, row, text};

use super::super::parts::{button, chip, dot, giving_way, glyph, hairline, mono_provider, name_text, project_label};
use super::super::workers::{badge, row_count};
use super::editors::rename_field;
use crate::list::Admission;
use crate::list::filter::last_turn_ms;
use crate::list::time::ago;
use crate::state::row_menu::more_key;
use crate::state::session_list::row_key;
use crate::state::{MenuAnchor, State, TitleStatus, display_name, row_model_label, row_tokens_label, title_status};
use crate::tokens::glyphs::{CIRCLE_CHECK, DRAFT, FORK, FORKED_FROM, MORE, NOTE, Status, WORKERS};
use crate::tokens::layout::points;
use crate::tokens::{Theme, Tone, opacity, radii, size};

/// The machine's caption shrinks this many times faster than the project, so it is gone before the project truncates.
const MACHINE_GIVES_WAY: f32 = 1000.0;

pub(super) fn session_row(s: &State, r: &SessionRow, t: &Theme) -> El {
    let (name, prompt) = display_name(r, s.data().meta.sessions.get(r.id.as_str()));
    // An open worker is read under its owner's row.
    let (open, picked) = (s.active_id().is_some_and(|id| s.row_for(id) == r.id), s.is_picked(&r.id));
    let status = s.row_status(r);
    if s.renaming() == Some(&r.id) {
        return renaming_row(s, r, name, status, (open, picked), t);
    }
    let font = if status == Status::Unread { t.font.item_strong } else { t.font.item };
    let retitle = title_status(s.data(), &r.id);
    let dim = retitle.as_ref().is_some_and(|r| !r.failed) || s.offline(&r.machine);
    let ink = if dim { t.p.muted } else { t.p.text };
    let body = col().w_full().pl(t.space.lg).child(row().w_full().child(name_text(name.clone(), "title", font).color(ink)));
    let viewing = s.viewing_worker().filter(|_| open);
    let body = match (retitle, viewing, s.workers.admission(&r.id).and_then(Admission::says), prompt) {
        (Some(retitle), ..) => body.child(title_status_line(retitle, t)),
        (None, Some(worker), ..) => body.child(viewing_line(s.worker_name(worker), t)),
        (None, None, Some(says), _) => body.child(admitted_line(s, &r.id, says, t)),
        (None, None, None, Some(prompt)) => body.child(prompt_line(prompt, t)),
        (None, None, None, None) => body,
    };
    let lines = col()
        .grow(size::FILL)
        .min_w(size::ZERO)
        .py(t.space.sm)
        .pr(t.space.md)
        .gap(t.space.xxs)
        .child(head(s, r, status, (open, picked), t))
        .child(body.child(facts(s, r, t)).children(tags(s, r, t)).children(origin(s, r, t)).children(spawned(s, r, t)));
    let rail = el().w(size::ROW_RAIL).self_stretch();
    let content = row().w_full().child(if open { rail.fill(t.p.accent) } else { rail }).child(lines);
    let (id, menu_id) = (r.id.clone(), r.id.clone());
    let row_el = button(col().key(row_key(&r.id)).label(name).w_full())
        .role("option")
        .hover_group()
        .checked(open || picked)
        .on_press(move |s: &mut WindowShell, tx: &mut Tx| s.session_mut().press_row(&id, tx.mods()))
        .on_secondary_press(move |s: &mut WindowShell, at, _tx| s.session_mut().open_row_menu(menu_id.clone(), MenuAnchor::Point(at)))
        .child(content)
        .child(hairline(t))
        .child(more(s, r, t));
    // An open or picked row keeps its tint under the pointer rather than taking the hover fill.
    match (open, picked) {
        (true, _) => row_el.fill(t.p.selection),
        (false, true) => row_el.fill(t.p.picked),
        (false, false) => row_el.hover_fill(t.p.hover),
    }
}

/// The row while its name is edited: the status gutter, then
/// the field across the row's padding in place of its lines; no press and no ⋯ while it is up.
fn renaming_row(s: &State, r: &SessionRow, name: String, status: Status, (open, picked): (bool, bool), t: &Theme) -> El {
    let rail = el().w(size::ROW_RAIL).self_stretch();
    let lines = row()
        .grow(size::FILL)
        .min_w(size::ZERO)
        .py(t.space.sm)
        .pr(t.space.md)
        .center_y()
        .child(row().w(t.space.lg).child(gutter(status, picked, t)))
        .child(rename_field(s, t).grow(size::FILL).min_w(size::ZERO));
    let content = row().w_full().child(if open { rail.fill(t.p.accent) } else { rail }).child(lines);
    let row_el = col().key(row_key(&r.id)).label(name).role("option").checked(open || picked).w_full().child(content).child(hairline(t));
    match (open, picked) {
        (true, _) => row_el.fill(t.p.selection),
        (false, true) => row_el.fill(t.p.picked),
        (false, false) => row_el,
    }
}

/// The status gutter (`pl-4`: the dot `left-1.5` in it, the check `left-0.5`), the provider's mark and the project's
/// whole label in the accent (muted while its machine is offline), a remote's quiet `· <machine>` that gives way first, an unsent
/// draft mark when present on an unselected row, and the time since the last turn.
fn head(s: &State, r: &SessionRow, status: Status, (open, picked): (bool, bool), t: &Theme) -> El {
    let offline = s.offline(&r.machine);
    let (ink, tone) = if offline { (t.p.muted, Tone::Muted) } else { (t.p.accent, Tone::Accent) };
    let remote = r.machine != MachineId::Local;
    // Beside a caption the project's floor would leave a gap after a short name; the caption gives way first anyway.
    let project = if remote {
        text(r.project.clone()).shrink().truncate().min_w(size::ZERO).key("project").font(t.font.control_strong).color(ink)
    } else {
        project_label(&s.project_label(r), "project", t.font.control_strong, tone, t)
    };
    let machine = remote.then(|| {
        let says = format!("· {}", s.data().label_of(&r.machine));
        text(says).key("machine").font(t.font.caption).color(t.p.muted).shrink_by(MACHINE_GIVES_WAY).min_w(size::ZERO).truncate()
    });
    let named = row().shrink().min_w(size::ZERO).gap(t.space.xs).center_y().child(mono_provider(r.provider, tone, t)).child(project);
    let draft = (!open && s.has_draft(&r.id)).then(|| {
        let color = if offline { t.p.muted } else { t.p.warning };
        glyph(&DRAFT, size::META_ICON).color(color).key("draft").label("Unsent draft").help("Unsent draft")
    });
    let updated = text(ago(s.shared().now_ms(), last_turn_ms(r))).key("updated").font(t.font.caption).color(t.p.muted);
    let trailing = row().gap(t.space.xs).center_y().children(draft).child(updated);
    row()
        .w_full()
        .center_y()
        .child(row().w(t.space.lg).child(gutter(status, picked, t)))
        .child(named.children(machine))
        .child(el().grow(size::FILL).min_w(t.space.sm))
        .child(trailing)
}

/// The status dot in the left padding (`left-1.5`), or the check (`left-0.5`) while picked.
fn gutter(status: Status, picked: bool, t: &Theme) -> El {
    if picked {
        row().pl(t.space.xxs).child(glyph(&CIRCLE_CHECK, size::META_ICON).color(t.p.accent).key("picked").label("picked"))
    } else {
        row().pl(t.space.xs + t.space.xxs).child(dot(status, size::ROW_DOT, t))
    }
}

/// The open worker's name in its owner's prompt line.
fn viewing_line(worker: String, t: &Theme) -> El {
    let says = name_text(format!("viewing {worker}"), "viewing", t.font.detail).color(t.p.accent);
    row().key("viewing-line").w_full().gap(t.space.xs).center_y().child(glyph(&WORKERS, size::META_ICON).color(t.p.accent)).child(says)
}

/// How many workers brought the row into a filtered list, in place of its prompt; a press shows the ones the name box
/// matches.
fn admitted_line(s: &State, id: &SessionId, says: String, t: &Theme) -> El {
    let named = matches!(s.workers.admission(id), Some(Admission::Matching(_)));
    let query = if named { s.filters.text.text.trim().to_owned() } else { String::new() };
    let id = id.clone();
    let line = row().key("admitted-line").label(says.clone()).gap(t.space.xs).center_y().radius(radii::CONTROL).hover_group();
    let line = button(line).self_start().on_press(move |s: &mut WindowShell, tx: &mut Tx| s.session_mut().show_workers(&id, &query, tx));
    line.child(glyph(&WORKERS, size::META_ICON).color(t.p.accent_soft).group_color(t.p.accent))
        .child(name_text(says, "admitted", t.font.detail).color(t.p.accent_soft).group_color(t.p.accent))
}

fn prompt_line(prompt: String, t: &Theme) -> El {
    let marker = text("›").font(t.font.detail).color(t.p.muted);
    row()
        .key("prompt-line")
        .w_full()
        .gap(t.space.xxs)
        .center_y()
        .child(marker)
        .child(name_text(prompt, "prompt", t.font.detail).color(t.p.muted))
}

/// A regenerated title's state in place of the prompt line, still: muted while out, in danger once failed.
fn title_status_line(retitle: TitleStatus, t: &Theme) -> El {
    let ink = if retitle.failed { t.p.danger } else { t.p.muted };
    row().key("title-status-line").w_full().child(name_text(retitle.says, "title-status", t.font.detail).color(ink))
}

/// The ⋯ that opens the row's actions, shown while the row is hovered or holds focus, and while its menu is open: pinned
/// over the row's right edge (`pr-1.5`), centred down it, so it takes no width from the row's lines.
fn more(s: &State, r: &SessionRow, t: &Theme) -> El {
    let id = r.id.clone();
    let open = s.row_menu().is_some_and(|m| m.session == r.id && m.anchor == MenuAnchor::More);
    let more = button(row().key(more_key(&r.id)).label("Session actions").size(size::MORE, size::MORE).center().radius(radii::CONTROL))
        .hover_fill(t.p.hover)
        .on_press(move |s: &mut WindowShell| s.session_mut().open_row_menu(id.clone(), MenuAnchor::More))
        .child(glyph(&MORE, size::MORE_ICON).color(t.p.muted));
    let more = if open { more } else { more.group_opacity(opacity::HIDDEN, opacity::SHOWN) };
    col().pin(None, Some(size::ZERO), Some(t.space.xs + t.space.xxs), Some(size::ZERO)).center().child(more)
}

/// The facts line: the model and effort on the left (giving way, and yielding on a row too narrow for every floor), and
/// the fork count, note mark, workers count and context size aligned to the right edge under the timestamp.
fn facts(s: &State, r: &SessionRow, t: &Theme) -> El {
    let context = s.live_context(&r.id).unwrap_or(r.total_tokens);
    let tokens = text(row_tokens_label(context)).key("tokens").font(t.font.caption).color(t.p.muted);
    let workers = s.workers.tally(&r.id);
    let counted = workers.map_or(0, |tally| row_count(tally).len());
    let note = s.data().meta.sessions.get(r.id.as_str()).is_some_and(|m| m.note.is_some());
    let width = points(s.sidebar.width());
    let tight = !t.row_forks(width, note, counted);
    let forks = if tight { 0 } else { s.children_of(&r.id) };
    let room = t.row_model(width, forks > 0, note, counted);
    let model = row_model_label(s.data(), r).filter(|_| room);
    let has_model = model.is_some();
    let model = model.map(|m| giving_way(text(m.clone()), &m, t).key("model").font(t.font.caption).color(t.p.muted));
    let mut right = row().gap(t.space.sm).center_y();
    if forks > 0 {
        let label = if forks == 1 { "1 fork or copy".to_owned() } else { format!("{forks} forks or copies") };
        let count = text(forks.to_string()).key("forks").label(label).font(t.font.caption).color(t.p.accent_soft);
        right = right.child(lineage(glyph(&FORK, size::META_ICON).color(t.p.accent_soft), count, t));
    }
    if note {
        right = right.child(glyph(&NOTE, size::META_ICON).color(t.p.muted).key("note").label("Has a note"));
    }
    right = right.children(workers.map(|tally| badge(&r.id, tally, tight, t)));
    right = right.child(tokens);
    let spacer = el().grow(size::FILL).min_w(if has_model { t.space.sm } else { size::ZERO });
    let right = if tight { right.shrink().min_w(size::ZERO) } else { right };
    row().w_full().pt(t.space.xxs).center_y().children(model).child(spacer).child(right)
}

/// The tag chips' line (`mt-1`): as many as the sidebar's width leaves room for (`Theme::row_tags`), long names giving
/// way, the rest counted in "+N".
fn tags(s: &State, r: &SessionRow, t: &Theme) -> Option<El> {
    let data = s.data();
    let meta = data.meta.sessions.get(r.id.as_str()).filter(|m| !m.tags.is_empty())?;
    let shown = t.row_tags(points(s.sidebar.width()));
    let more = meta.tags.len().saturating_sub(shown);
    let chips = row().shrink().min_w(size::ZERO).gap(t.space.xs).center_y();
    let line = row().key("tags").w_full().pt(t.space.xs).gap(t.space.sm).center_y();
    let line = line.child(chips.children(meta.tags.iter().take(shown).map(|tag| chip(tag, data.tag_color(tag), t))));
    Some(line.children((more > 0).then(|| text(format!("+{more}")).key("more-tags").font(t.font.caption).color(t.p.muted))))
}

/// Where the session was forked or copied from (`mt-1`), bordered, its name giving way so a long one never pushes past
/// the row. While the list holds the parent, a press opens it (the border and text taking the accent under the
/// pointer); otherwise the badge is dimmed and does nothing.
fn origin(s: &State, r: &SessionRow, t: &Theme) -> Option<El> {
    let parent = parent_of(r)?;
    let how = if r.lineage.forked_from.is_some() { "Forked" } else { "Copied" };
    let listed = s.data().row(parent).is_some();
    let says = if listed { format!("{how} from this session: open it") } else { format!("{how} from {parent} (not in list)") };
    Some(came_from(s, "origin", parent, s.data().name_of(parent), says, t))
}

/// Which session spawned a worker kept in the sidebar.
fn spawned(s: &State, r: &SessionRow, t: &Theme) -> Option<El> {
    let parent = r.spawned_by.as_ref().filter(|_| s.workers.graph().is_promoted_worker(&r.id))?;
    let name = s.worker_name(parent);
    let says = format!("Spawned by {name}");
    Some(came_from(s, "spawned-by", parent, name, says, t))
}

/// The badge `key` naming the session a row came from, `says` telling assistive tools how.
fn came_from(s: &State, key: &str, parent: &SessionId, name: String, says: String, t: &Theme) -> El {
    let listed = s.data().row(parent).is_some();
    // Without its own group the badge's text would follow the row's hover.
    let lit = |el: El| if listed { el.group_color(t.p.accent) } else { el };
    let from = lit(name_text(format!("from {name}"), "from", t.font.caption).color(t.p.muted));
    let mark = lit(glyph(&FORKED_FROM, size::META_ICON).color(t.p.muted));
    let badge = lineage(mark, from, t)
        .key(key.to_owned())
        .label(says)
        .px(t.space.xs + t.space.xxs)
        .py(t.space.xxs)
        .radius(radii::CONTROL)
        .border(size::BORDER, t.p.border)
        .shrink()
        .min_w(size::ZERO);
    let badge = if listed {
        let parent = parent.clone();
        button(badge).hover_group().hover_border(t.p.accent).on_press(move |s: &mut WindowShell| s.session_mut().select(&parent))
    } else {
        badge.opacity(opacity::DISABLED)
    };
    row().key(format!("{key}-line")).w_full().pt(t.space.xs).child(badge)
}

/// A lineage fact: its glyph (drawn, as fonts lack ⮌ and ⑂) before its text.
fn lineage(mark: El, says: El, t: &Theme) -> El {
    row().gap(t.space.xxs).center_y().child(mark).child(says)
}
