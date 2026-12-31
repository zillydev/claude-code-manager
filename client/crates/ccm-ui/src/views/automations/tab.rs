//! The Automations tab: its name box with Settings and Hide sidebar beside it, "+ New" and the work filter, then every
//! automation under what it needs: a dot, the repo or space it is under and how long since it moved, its name (semibold
//! while it needs the user), what it says, and its schedule with its workspace's sessions counted at the right. The footer
//! counts the automations and names the one due next.

use crate::WindowShell;
use ccm_domain::backend::automations::{AutomationView, RunStatus};
use ccm_domain::machines::focus::escape::KeyFocus;
use ccm_domain::workers::WorkerTally;
use rune::{El, Tx, col, el, row, text};

use super::super::parts::{boxed, button, dot, field_clear, field_line, glyph, hairline, input, name_text, padded_scrolling, scrolling};
use super::super::sessions::{new_button, sidebar_tools, work_filter};
use super::{BETWEEN, run_name, sessions};
use crate::list::automations::{Asks, Group, Need, moved_ms, needs, says, schedule};
use crate::state::automations::Page;
use crate::state::menus::FILTER_ROW;
use crate::state::{Menu, State, run_status};
use crate::tokens::glyphs::PAUSE;
use crate::tokens::{Theme, radii, size};

pub(in crate::views) fn pane(s: &State, t: &Theme) -> El {
    let (asks, chats) = (s.automation_asks(), s.chat_tallies());
    let groups = s.listed_automations(&asks);
    let body = if groups.is_empty() {
        empty(s, t)
    } else {
        let mut list = col().key("automation-rows").w_full();
        for (group, rows) in groups {
            list = list.child(group_head(group, rows.len(), t)).child(hairline(t));
            list = list.children(rows.into_iter().map(|a| automation(s, a, &asks, chats.get(a.id.as_str()), group, t)));
        }
        list
    };
    let body = body.on_layout_tx(|s: &mut WindowShell, rect: [f32; 4], tx: &mut Tx| s.session_mut().automation_rows_laid(rect[3], tx));
    let viewport = col().key("automation-list").role("listbox").w_full().grow(size::FILL).min_h(size::ZERO).child(body);
    let viewport =
        viewport.on_layout_tx(|s: &mut WindowShell, rect: [f32; 4], tx: &mut Tx| s.session_mut().automation_list_laid(rect[3], tx));
    let list = if s.automations_overflow() { scrolling(viewport, t) } else { padded_scrolling(viewport, t) };
    let error = s.data().automations.error.as_ref().map(|why| {
        let says = text(format!("Can’t read the automations: {why}")).key("automations-error").role("alert").w_full().wrap_anywhere();
        col().w_full().px(t.space.md).py(t.space.sm).child(says.font(t.font.caption).color(t.p.warning))
    });
    col().child(bar(s, t)).children(error).child(list).child(footer(s, t))
}

fn bar(s: &State, t: &Theme) -> El {
    let hint = "Filter automations…";
    let field = input(&s.automations.text, t.font.control, "automation-filter", "Filter automations by name or work", hint, t)
        .single_line()
        .grow(size::FILL)
        .min_w(size::ZERO)
        .on_edit(|s: &mut WindowShell| &mut s.session_mut().automations.text)
        .on_focus_change(|s: &mut WindowShell, focused: bool, _tx: &mut Tx| s.session_mut().focus_moved(KeyFocus::Other, focused));
    let mut line = field_line("automation-filter-box", field, |s: &mut WindowShell| s.session_mut().automations.text.focused = true, t)
        .grow(size::FILL)
        .min_w(size::ZERO);
    if !s.automations.text.text.is_empty() {
        line = line.child(
            field_clear("automation-filter-clear", "Clear the filter", t)
                .on_press(|w: &mut WindowShell| w.session_mut().clear_automation_text()),
        );
    }
    let top = row().w_full().gap(t.space.xs).center_y().child(boxed(line, t)).child(sidebar_tools(t));
    let makes = s.automation_target().map(|target| {
        let (name, place) = target.says(&s.data().projects);
        format!("{name} in {place}")
    });
    let new = s.data().works_automations().then(|| {
        new_button(Menu::NewAutomation, "New automation", makes, t, |s: &mut WindowShell, _tx: &mut Tx| s.session_mut().new_automation())
    });
    let controls = row().key(FILTER_ROW).w_full().flex_wrap().gap(t.space.xs).center_y().children(new).child(work_filter(s, t));
    let bar = col().key("filter-bar").w_full().padding(t.space.sm).gap(t.space.xs).child(top).child(controls);
    col().w_full().child(bar).child(hairline(t))
}

fn empty(s: &State, t: &Theme) -> El {
    let says = if !s.data().works_automations() {
        "The ccm daemon is older than this app. Restart it to work automations."
    } else if s.automations().is_empty() {
        "No automations yet. + New opens a chat that writes one with you."
    } else {
        "No automation matches."
    };
    col().w_full().padding(t.space.lg).child(text(says).key("automations-empty").wrap().font(t.font.control).color(t.p.muted))
}

fn group_head(group: Group, n: usize, t: &Theme) -> El {
    row()
        .key(format!("group-{group:?}").to_lowercase())
        .w_full()
        .pl(size::ROW_RAIL + t.space.lg)
        .pr(t.space.md)
        .py(t.space.xs + t.space.xxs)
        .gap(t.space.xs + t.space.xxs)
        .center_y()
        .fill(t.p.bg)
        .child(text(group.label()).key("group-name").font(t.font.t.caption_caps).color(t.p.muted))
        .child(text(format!("({n})")).key("group-count").font(t.font.caption).color(t.p.dim))
}

/// What stands in the row's gutter: a pause for one that is not scheduled, else a dot for what it needs or does.
fn gutter(a: &AutomationView, asks: &Asks<'_>, group: Group, t: &Theme) -> El {
    let need = needs(a, asks).first().copied();
    let broken = need.is_some_and(|need| match need {
        Need::Unopened(run) => run.status == RunStatus::Failed,
        Need::Clock | Need::History(_) | Need::StuckCancel(_) => true,
        Need::Answer(_) | Need::Stale => false,
    });
    let plain = |ink| el().key("status").size(size::ROW_DOT, size::ROW_DOT).radius(radii::PILL).fill(ink);
    let mark = match (&a.active, group) {
        (_, Group::NeedsYou) => plain(if broken { t.p.danger } else { t.p.warning }),
        (Some(run), _) => dot(run_status(run.status), size::ROW_DOT, t),
        (None, Group::Paused) => glyph(&PAUSE, size::CHECKBOX_ICON).color(t.p.muted).key("paused").label("paused"),
        (None, _) => plain(t.p.dim),
    };
    row().w(t.space.lg).h_full().center().child(mark)
}

fn automation(s: &State, a: &AutomationView, asks: &Asks<'_>, chats: Option<&WorkerTally>, group: Group, t: &Theme) -> El {
    let name = s.automation_name(&a.id);
    let shown = s.automation_shown().filter(|page| page.automation() == a.id);
    let quiet = group == Group::Paused;
    let (line, next, moved) = s.with_clock(|clock| (says(a, asks), schedule(a, clock), moved_ms(a).map(|at| clock.ago(at))));
    // The open run stands where the row says what needs the user, as the open worker does on a session's row.
    let viewing = shown.as_ref().filter(|p| matches!(p, Page::Run { .. })).map(|p| format!("viewing {}", run_name(s.run_number(p))));
    let (line, ink) = match viewing {
        Some(viewing) => (Some(viewing), t.p.accent),
        None => (line, t.p.muted),
    };
    let place = name_text(name.place.clone(), "place", t.font.control_strong).color(if quiet { t.p.muted } else { t.p.accent });
    let when = moved.map(|says| text(says).key("moved").font(t.font.caption).color(t.p.muted));
    let head = row()
        .w_full()
        .center_y()
        .child(gutter(a, asks, group, t))
        .child(place)
        .child(el().grow(size::FILL).min_w(t.space.sm))
        .children(when);
    let font = if group == Group::NeedsYou { t.font.item_strong } else { t.font.item };
    let font = if name.untitled { font.italic() } else { font };
    let title = name_text(name.name.clone(), "title", font).color(if quiet { t.p.muted } else { t.p.text });
    let says = line.map(|says| {
        let mark = text("›").font(t.font.detail).color(ink);
        row().key("says").w_full().gap(t.space.xs).center_y().child(mark).child(name_text(says, "says-text", t.font.detail).color(ink))
    });
    let next = next.map(|says| name_text(says, "schedule", t.font.caption).min_w(size::ZERO).color(t.p.muted));
    let chats = chats.map(|tally| sessions::count(tally, t));
    let facts = (next.is_some() || chats.is_some()).then(|| {
        let spacer = el().grow(size::FILL).min_w(t.space.sm);
        row().key("facts").w_full().center_y().children(next).child(spacer).children(chats)
    });
    let body = col().w_full().pl(t.space.lg).gap(t.space.xxs).child(title).children(says).children(facts);
    let lines = col().grow(size::FILL).min_w(size::ZERO).py(t.space.sm).pr(t.space.md).gap(t.space.xxs).child(head).child(body);
    let rail = el().w(size::ROW_RAIL).self_stretch();
    let content = row().w_full().child(if shown.is_some() { rail.fill(t.p.accent) } else { rail }).child(lines);
    let (id, label) = (a.id.clone(), format!("{} {BETWEEN} {}", name.place, name.name));
    let row_el = button(col().key(format!("automation:{}", a.id)).label(label).w_full())
        .role("option")
        .checked(shown.is_some())
        .on_press(move |s: &mut WindowShell| s.session_mut().open_automation(&id))
        .child(content)
        .child(hairline(t));
    if shown.is_some() { row_el.fill(t.p.selection) } else { row_el.hover_fill(t.p.hover) }
}

/// `5 automations · next: MacBook backup 23:00`.
fn footer(s: &State, t: &Theme) -> El {
    let all = s.automations();
    let count = if all.len() == 1 { "1 automation".to_owned() } else { format!("{} automations", all.len()) };
    let due = all.iter().filter(|a| a.enabled).filter_map(|a| Some((a.next_ms?, a))).min_by_key(|(at, _)| *at);
    let next = due.map(|(at, a)| format!(" {BETWEEN} next: {} {}", s.automation_name(&a.id).name, s.with_clock(|clock| clock.next(at))));
    let says = format!("{count}{}", next.unwrap_or_default());
    let line = row().w_full().px(t.space.sm).py(t.space.xs + t.space.xxs).center_y();
    col()
        .key("automations-footer")
        .w_full()
        .child(hairline(t))
        .child(line.child(text(says).key("automations-total").shrink().truncate().font(t.font.caption).color(t.p.muted)))
}
