//! The find field's popup at its caret: an anchor on the caret line (read through `Cx::caret` only while a popup is
//! up, since reading it re-runs the view on every caret move) and, under it, the suggestions or the MiniCalendar with
//! its optional `hh:mm`. It is not modal: presses inside keep the field focused, so typing goes on; while the time
//! field has focus the popup hangs under the find field's box instead.

use crate::WindowShell;
use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{Align, Cx, El, Side, Tx, col, el, row, text};

use super::super::parts::{field, popover};
use super::FIND_FIELD;
use crate::search::calendar::{Day, Month, WEEKDAYS};
use crate::search::complete::{Popup, Suggestion};
use crate::state::State;
use crate::tokens::{Theme, ems, radii, size};

const ANCHOR: &str = "find-caret";

pub(in crate::views) fn popup(s: &State, cx: &mut Cx<WindowShell>, t: &Theme) -> Vec<El> {
    let Some((popup, _)) = s.find_popup() else { return Vec::new() };
    let body = match popup {
        Popup::List(list) => suggestions(s, &list, t),
        Popup::Calendar { key, .. } => calendar(s, key, t),
    };
    let hang = |anchor: &str, body: El| {
        popover(body.anchored_fit(anchor, Side::Bottom, Align::Start, size::MENU_GAP), t).preserve_focus_on_press(true)
    };
    let Some([x, y, w, h]) = cx.caret(FIND_FIELD) else {
        return if s.find.time.focused { vec![hang(FIND_FIELD, body)] } else { Vec::new() };
    };
    // The anchor reaches down past the field's padding and border, so the popup hangs a gap under the field's box.
    let below = t.space.xs + size::BORDER;
    let anchor = el().key(ANCHOR).absolute(x, y).size(w, h + below).unmirrored().a11y_hidden();
    vec![anchor, hang(ANCHOR, body)]
}

fn suggestions(s: &State, list: &[Suggestion], t: &Theme) -> El {
    let rows = list.iter().enumerate().map(|(at, item)| {
        let line = row()
            .key(format!("complete-{at}"))
            .role("option")
            .label(item.label.clone())
            .checked(at == s.find.cursor)
            .w_full()
            .px(t.space.md)
            .py(t.space.xs + t.space.xxs)
            .gap(t.space.sm)
            .center_y()
            .focusable(false)
            .hover_fill(t.p.hover)
            .on_press(move |s: &mut WindowShell| s.session_mut().take_suggestion(at))
            .child(text(item.label.clone()).key("label").shrink().truncate().font(t.font.detail).color(t.p.text));
        let line = match &item.detail {
            Some(detail) => line
                .child(el().grow(size::FILL))
                .child(text(detail.clone()).key("detail").shrink().truncate().font(t.font.caption).color(t.p.muted)),
            None => line,
        };
        if at == s.find.cursor { line.fill(t.p.hover) } else { line }
    });
    col().key("find-complete").role("listbox").label("Suggestions").min_w(t.em(ems::MENU_MIN)).max_w(size::MENU_MAX_W).children(rows)
}

/// A month of days for `key`'s value: ‹ • › move it, a day goes into the query.
fn calendar(s: &State, key: &str, t: &Theme) -> El {
    let Some(shown) = s.calendar_month() else { return el() };
    let step = |w: &mut WindowShell, by| w.session_mut().step_calendar(by);
    month(shown, s.today(), &[], step, |w, day| w.session_mut().pick_day(day), t)
        .key("find-calendar")
        .role("dialog")
        .label(format!("Pick a date for {key}:"))
        .child(time(s, t))
}

/// `shown`'s name over its grid, `picked` days ringed: `step` moves it a month back, to today's or on, `pick` takes a day.
pub(in crate::views) fn month(
    shown: Month,
    today: Option<Day>,
    picked: &[Day],
    step: fn(&mut WindowShell, Option<bool>),
    pick: fn(&mut WindowShell, Day),
    t: &Theme,
) -> El {
    let arrow = |k: &str, says: &str, label: &str, by: Option<bool>| {
        cell(k, label, t)
            .on_press(move |s: &mut WindowShell| step(s, by))
            .child(text(says.to_owned()).font(t.font.control).color(t.p.muted))
    };
    // The month's name lines up with the day numbers, which sit centred in their cells.
    let head = row()
        .w_full()
        .pl(t.space.sm)
        .center_y()
        .child(text(shown.label()).key("cal-month").font(t.font.control_strong).color(t.p.text))
        .child(el().grow(size::FILL))
        .child(arrow("cal-prev", "‹", "Previous month", Some(false)))
        .child(arrow("cal-today", "•", "This month", None))
        .child(arrow("cal-next", "›", "Next month", Some(true)));
    let weekdays = row().children(WEEKDAYS.map(|d| cell_box().child(text(d).font(t.font.caption).color(t.p.muted))));
    let days = shown.grid();
    let cells = |d: &Day| {
        let cell = day(*d, shown, today, t).on_press({
            let d = *d;
            move |s: &mut WindowShell| pick(s, d)
        });
        if picked.contains(d) { cell.border(size::BORDER, t.p.accent) } else { cell }
    };
    let weeks = days.chunks(WEEKDAYS.len()).map(|week| row().children(week.iter().map(cells)));
    col().gap(t.space.xxs).child(head).child(weekdays).children(weeks)
}

/// The optional `hh:mm` a picked day carries; Return takes the typed day (else today) at it.
fn time(s: &State, t: &Theme) -> El {
    let input = field(&s.find.time, t.font.mono_small, "cal-time", "Time, hh:mm", "hh:mm", t)
        .w(size::CAL_TIME_W)
        .on_edit(|s: &mut WindowShell| &mut s.session_mut().find.time)
        .on_submit(|s: &mut WindowShell, _tx: &mut Tx| s.session_mut().take_calendar_time())
        .on_focus_change(|s: &mut WindowShell, focused: bool, _tx: &mut Tx| s.session_mut().focus_moved(KeyFocus::Other, focused));
    row()
        .w_full()
        .pl(t.space.sm)
        .pt(t.space.xxs)
        .gap(t.space.sm)
        .center_y()
        .child(text("Time").font(t.font.control).color(t.p.muted))
        .child(input)
        .child(text("optional").font(t.font.control).color(t.p.muted))
}

fn day(d: Day, month: Month, today: Option<Day>, t: &Theme) -> El {
    let (font, color) = match (Some(d) == today, month.contains(d)) {
        (true, _) => (t.font.control_bold, t.p.accent),
        (false, true) => (t.font.control, t.p.text),
        (false, false) => (t.font.control, t.p.dim),
    };
    cell(&format!("cal-day:{}", d.iso()), &d.iso(), t).child(text(d.day.to_string()).font(font).color(color))
}

/// A pressable square that never takes focus.
fn cell(key: &str, label: &str, t: &Theme) -> El {
    cell_box().key(key).role("button").label(label).focusable(false).radius(radii::CONTROL).hover_fill(t.p.hover)
}

fn cell_box() -> El {
    row().size(size::CAL_CELL, size::CAL_CELL).center()
}
