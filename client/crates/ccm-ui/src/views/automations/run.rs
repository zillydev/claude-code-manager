//! One run: how it stands and which attempt is shown, the sessions that attempt started, each with the way into its
//! conversation, and all the script wrote, followed to its end while it runs.

use crate::WindowShell;
use std::borrow::Cow;

use ccm_domain::SessionId;
use ccm_domain::backend::automations::{AttemptView, RunStatus, RunView};
use ccm_domain::backend::request::RequestBody;
use rune::{El, ScrollSpec, Tx, col, el, row, text};

use super::super::parts::{
    button, dot, failure_card, glyph, hairline, name_text, padded_scrolling, provider_glyph, text_button, transcript_scrolling,
};
use super::overview::forward;
use super::{action, back, bar, blocks, caption, facts, more, path, run_name, section_gap, status_pill};
use crate::list::automations::{Start, lasted, ran_ms, run_says, script, starts};
use crate::list::time::{MINUTE_MS, ago};
use crate::state::automations::{LogLine, Page, RunLog};
use crate::state::{State, display_name, row_model_label};
use crate::tokens::glyphs::{CHEVRON_LEFT, CHEVRON_RIGHT, COPY, REFRESH, SQUARE, Status};
use crate::tokens::motion::STILL_GROWTH;
use crate::tokens::{Theme, Tone, opacity, radii, runs, size};

pub(super) fn run(s: &State, automation: &str, page: &Page, t: &Theme) -> El {
    let shown = s.shown_run();
    let head = head(s, automation, page, shown.map(|(run, _)| run), t);
    let page = col().child(head).child(hairline(t));
    let Some((run, number)) = shown else {
        let Some(why) = s.run_failure() else {
            return page.child(col().w_full().grow(size::FILL).center().child(quiet("Reading the run…", "run-reading", t)));
        };
        let retry = text_button("run-retry", "Retry", t).on_press(|w: &mut WindowShell| w.session_mut().read_run_again());
        let card = failure_card("run", "Couldn’t read this run", why, vec![row().child(retry)], t);
        return page.child(padded_scrolling(col().w_full().grow(size::FILL).min_h(size::ZERO).child(blocks(vec![card], t)), t));
    };
    let attempt = number.and_then(|n| run.attempt(n));
    let mut body = col().key("run-body").w_full().grow(size::FILL).min_h(size::ZERO).px(t.space.lg).pt(t.space.lg + t.space.xs);
    body = body.pb(t.space.lg - t.space.xs).gap(runs::BLOCK_GAP);
    let Some(attempt) = attempt else {
        let says =
            if run.attempts.is_empty() && run.number == 0 { "No history holds this run any more.".to_owned() } else { run_says(run) };
        return page.child(strip(s, run, None, t)).child(hairline(t)).child(body.child(quiet(&says, "run-never", t)));
    };
    if !attempt.sessions.is_empty() {
        body = body.child(caption(format!("SPAWNED SESSIONS ({})", attempt.sessions.len()), "run-sessions", t));
        body = body.children(attempt.sessions.iter().map(|id| session(s, id, t))).child(section_gap());
    }
    page.child(strip(s, run, Some(attempt), t)).child(hairline(t)).child(output(s, automation, run, attempt, body, t))
}

fn quiet(says: &str, key: &str, t: &Theme) -> El {
    text(says.to_owned()).key(key).wrap().font(t.font.control).color(t.p.muted)
}

fn head(s: &State, automation: &str, page: &Page, run: Option<&RunView>, t: &Theme) -> El {
    let to = automation.to_owned();
    let back = back(t).on_press(move |s: &mut WindowShell| s.session_mut().open_automation(&to));
    let number = text(run_name(s.run_number(page))).key("run-number").font(t.font.name).color(t.p.text);
    let left = path(back, &s.automation_name(automation), t.font.name, t).child(number);
    let free = !s.automation_busy(automation);
    let start = s.data().automations.get(automation).and_then(starts).filter(|_| free && run.is_some());
    let help =
        if start == Some(Start::Replaces) { "Cancel the run under way, then run this slot once more" } else { "Run its slot once more" };
    let again = action("run-again", help, Some(&REFRESH), "Re-run", start.is_some(), t);
    let again = if start.is_some() { again.on_press(|w: &mut WindowShell| w.session_mut().run_again()) } else { again };
    let live = run.filter(|r| !r.status.settled() && !matches!(r.status, RunStatus::Settling | RunStatus::Canceling));
    let cancel = action("run-cancel", "End the script and the sessions it started", Some(&SQUARE), "Cancel", free && live.is_some(), t);
    let cancel = match live.filter(|_| free) {
        Some(run) => {
            let (automation, run) = (automation.to_owned(), run.id.clone());
            cancel.on_press(move |s: &mut WindowShell| s.session_mut().cancel_run(&automation, &run))
        }
        None => cancel,
    };
    bar(left, vec![again, cancel, more(s, t)], t)
}

/// How an attempt ended, or that it has not.
fn exit(attempt: &AttemptView) -> Option<String> {
    match attempt.status {
        RunStatus::Quiet | RunStatus::Attention => Some("exit 0".to_owned()),
        RunStatus::Failed | RunStatus::Retrying => attempt.reason.clone().or_else(|| Some("reported failed".to_owned())),
        status if !status.settled() => Some("exit pending".to_owned()),
        _ => None,
    }
}

/// The line under the header: the status, when it was due, how long it ran, what started it and how it ended; at the right
/// which attempt is shown.
fn strip(s: &State, run: &RunView, attempt: Option<&AttemptView>, t: &Theme) -> El {
    let p = t.p;
    let latest = run.last_attempt().map(|a| a.number);
    // A past attempt stands by how it ended itself.
    let status = attempt.filter(|a| Some(a.number) != latest).map_or(run.status, |a| a.status);
    let says = |says: String, key: &str, ink| text(says).key(key).font(t.font.item).color(ink);
    let (due, now) = s.with_clock(|clock| (clock.moment(run.due_ms()), clock.now_ms));
    let mut line = vec![text(due).key("run-due").font(t.font.mono_control).color(p.text)];
    if let Some((attempt, ran)) = attempt.and_then(|a| Some((a, ran_ms(a, now)?))) {
        let took = if attempt.status.settled() {
            format!("took {}", lasted(ran))
        } else {
            format!("elapsed {}", if ran >= MINUTE_MS { ago(now, now - ran) } else { lasted(ran) })
        };
        line.push(says(took, "run-took", p.text));
    }
    let by = match (&run.slot, run.slot_ms) {
        (Some(slot), Some(_)) => format!("scheduled ({slot})"),
        (None, Some(_)) => "scheduled".to_owned(),
        (Some(slot), None) => format!("started by hand ({slot})"),
        (None, None) => "started by hand".to_owned(),
    };
    line.push(says(by, "run-by", p.muted));
    line.extend(attempt.and_then(exit).map(|exit| says(exit, "run-exit", p.muted)));
    if let Some(at) = run.retry_ms {
        line.push(says(format!("retrying in {}", s.with_clock(|clock| clock.until(at))), "run-retry", p.warning));
    }
    if run.stuck_cancel {
        line.push(says("its processes are still going".to_owned(), "run-stuck", p.danger));
    }
    let left = row().gap(t.space.md).center_y().child(status_pill(status, t)).child(facts(line, t.space.sm, t).flex_wrap());
    row()
        .key("run-strip")
        .w_full()
        .px(t.space.lg)
        .py(t.space.sm)
        .gap(t.space.md)
        .center_y()
        .child(left.shrink().min_w(size::ZERO))
        .child(el().grow(size::FILL))
        .children(attempt.map(|a| attempts(run, a.number, t)))
}

/// `‹ Attempt 1 of 3 ›`.
fn attempts(run: &RunView, shown: u32, t: &Theme) -> El {
    let at = run.attempts.iter().position(|a| a.number == shown).unwrap_or_default();
    let step = |key: &str, label: &str, icon, to: Option<&AttemptView>| {
        let shape = row().key(key).label(label).size(size::MORE, size::MORE).center().radius(radii::CONTROL);
        let mark = glyph(icon, size::META_ICON).color(t.p.muted);
        match to.map(|a| a.number) {
            Some(to) => {
                button(shape.hover_fill(t.p.hover)).on_press(move |s: &mut WindowShell| s.session_mut().show_attempt(to)).child(mark)
            }
            None => shape.role("button").disabled(true).opacity(opacity::DISABLED).child(mark),
        }
    };
    let word = |says: String, ink| text(says).font(t.font.item).color(ink);
    let says = row().key("run-attempt").gap(t.space.xs).center_y();
    let says = says.child(word("Attempt".to_owned(), t.p.muted)).child(word(shown.to_string(), t.p.text));
    let says = says.child(word(format!("of {}", run.attempts.len()), t.p.muted));
    row()
        .gap(t.space.xs)
        .center_y()
        .child(step("attempt-before", "The attempt before", &CHEVRON_LEFT, at.checked_sub(1).and_then(|i| run.attempts.get(i))))
        .child(says)
        .child(step("attempt-after", "The attempt after", &CHEVRON_RIGHT, run.attempts.get(at + 1)))
}

/// What the session asks the user, in a line.
pub(super) fn question(s: &State, id: &SessionId) -> Option<String> {
    let (card, _) = s.data().chat_of(id)?.card()?;
    Some(match &card.body {
        RequestBody::Questions { questions } => questions.first()?.text.clone(),
        RequestBody::Permission(ask) if ask.summary.is_empty() => format!("Allow {}?", ask.tool),
        RequestBody::Permission(ask) => format!("Allow {}: {}", ask.tool, ask.summary),
    })
}

fn session(s: &State, id: &SessionId, t: &Theme) -> El {
    let p = t.p;
    let shell = row().key(format!("run-session:{id}")).w_full().px(t.space.lg).py(t.space.md).gap(t.space.md).radius(radii::CARD);
    let shell = shell.fill(p.surface).border(size::BORDER, p.border);
    let Some(r) = s.data().row(id) else {
        // Its transcript was deleted, or its CLI has not written it yet.
        let says = format!("Session {id} is not listed.");
        return shell.child(name_text(says, "run-session-gone", t.font.item).color(p.muted));
    };
    let status = s.own_status(r);
    let (name, prompt) = display_name(r, s.data().meta.sessions.get(r.id.as_str()));
    let mut line: Vec<El> = Vec::new();
    let fact = |says: String, ink| text(says).font(t.font.control).color(ink);
    line.extend(row_model_label(s.data(), r).map(|m| fact(m, p.muted)));
    line.push(fact(s.with_clock(|clock| clock.ago(crate::list::filter::last_turn_ms(r))), p.muted));
    match status {
        Status::Waiting => line.push(fact("waiting on your answer".to_owned(), p.warning)),
        Status::Running | Status::Background => line.push(fact("running".to_owned(), p.at_work(false))),
        _ => {}
    }
    let asks = question(s, id).filter(|_| status == Status::Waiting).map(|q| format!("“{q}”")).or(prompt);
    let asks = asks.map(|says| {
        let mark = text("›").font(t.font.control).color(p.muted);
        let says = name_text(says, "run-session-asks", t.font.control).color(p.muted);
        row().w_full().gap(t.space.sm).center_y().child(mark).child(says)
    });
    let title = name_text(name, "run-session-name", t.font.item_strong).color(p.text);
    let lines = col().grow(size::FILL).min_w(size::ZERO).gap(t.space.xs + t.space.xxs).child(title).child(facts(line, t.space.sm, t));
    // The marks stand on the title's line, not halfway down the card.
    let marks = row().h(t.font.item.line_height).gap(t.space.sm).center_y();
    let marks = marks.child(row().w(size::ROW_DOT).child(dot(status, size::ROW_DOT, t)));
    let marks = marks.child(provider_glyph(r.provider, size::TOOL_ICON, Tone::Text, t)).self_start();
    let to = id.clone();
    let open = forward("run-session-open", "Open session", t).on_press(move |s: &mut WindowShell| s.session_mut().open_from_page(&to));
    shell.center_y().child(marks).child(lines.children(asks)).child(open)
}

/// The output in the room the page has left; the page scrolls once that is less than its least.
fn output(s: &State, automation: &str, run: &RunView, attempt: &AttemptView, above: El, t: &Theme) -> El {
    let command = s.data().automations.get(automation).and_then(|a| a.applied.as_ref()).map(|c| script(&c.command).to_owned());
    let copies = s.run_log().is_some_and(|log| !log.rows.is_empty());
    let copy = action("run-copy-log", "Copy the whole log", Some(&COPY), "Copy log", copies, t);
    let copy = if copies { copy.on_press(|s: &mut WindowShell, tx: &mut Tx| s.session_mut().copy_log(tx)) } else { copy };
    let head = row()
        .w_full()
        .gap(t.space.sm)
        .center_y()
        .child(caption("SCRIPT OUTPUT".to_owned(), "run-output", t))
        .children(command.map(|c| text(c).key("run-script").font(t.font.mono_control).color(t.p.text)))
        .child(el().grow(size::FILL))
        .child(copy);
    let shell = col().key("run-log").w_full().grow(size::FILL).min_h(runs::OUTPUT_MIN_H).clip_rounded(radii::CARD).radius(radii::CARD);
    let shell = shell.fill(t.p.terminal).border(size::BORDER, t.p.border);
    let body = match s.run_log() {
        Some(log) if log.rows.is_empty() => {
            let says = match (&log.error, log.live) {
                (Some(why), _) => why.clone(),
                (None, true) => "Nothing written yet.".to_owned(),
                (None, false) => "The script wrote nothing.".to_owned(),
            };
            col().w_full().grow(size::FILL).padding(t.space.lg).child(quiet(&says, "run-log-empty", t))
        }
        Some(log) => lines(log, t),
        None => col().w_full().grow(size::FILL),
    };
    let foot = s.run_log().map(|log| foot(log, run, attempt, t));
    above.child(head).child(shell.child(body).child(hairline(t)).children(foot))
}

fn lines(log: &RunLog, t: &Theme) -> El {
    let theme = *t;
    let rows = col()
        .key("run-lines")
        .w_full()
        .px(t.space.lg)
        .py(t.space.md)
        .growth(STILL_GROWTH)
        .selection_group(true)
        .virtual_rows(
            log.rows.len(),
            runs::LINE_H,
            |_: &WindowShell, at| Cow::Owned(at.to_string()),
            move |s: &WindowShell, at| {
                s.session().run_log().and_then(|log| log.rows.get(at)).map_or_else(el, |line| log_line(line, &theme))
            },
        )
        .virtual_rows_append_only();
    let viewport = col().key(log.key()).w_full().grow(size::FILL).min_h(size::ZERO).child(rows);
    let viewport = viewport.on_at_bottom_if(|s: &mut WindowShell, at: bool| s.session_mut().log_at_end(at));
    transcript_scrolling(viewport, ScrollSpec::stick_bottom(), t)
}

fn log_line(line: &LogLine, t: &Theme) -> El {
    let font = t.font.mono_control;
    let time = line.time.clone().filter(|_| !line.continued).unwrap_or_default();
    let time = text(time).font(font).color(t.p.dim);
    let ink = match (&line.time, line.stderr) {
        (None, _) => t.p.warning,
        (_, true) => t.p.muted,
        (_, false) => t.p.text,
    };
    let says = text(line.text.clone()).key("line").wrap_anywhere().selectable(true).selection_color(t.p.text_selection);
    row()
        .w_full()
        .min_h(runs::LINE_H)
        .py(t.space.xxs)
        .child(row().w(runs::TIME_W).child(time))
        .child(says.grow(size::FILL).min_w(size::ZERO).font(font).color(ink))
}

/// Whether more can come, how much there is, and whether the reader is at its end.
fn foot(log: &RunLog, run: &RunView, attempt: &AttemptView, t: &Theme) -> El {
    let p = t.p;
    let status = if Some(attempt.number) == run.last_attempt().map(|a| a.number) { run.status } else { attempt.status };
    let (says, ink) = match (log.live, status) {
        (true, RunStatus::Waiting) => ("still running", p.warning),
        (true, _) => ("still running", p.working),
        (false, RunStatus::Failed | RunStatus::Retrying) => ("ended", p.danger),
        (false, _) => ("ended", p.dim),
    };
    let word = |says: String, key: &str| text(says).key(key).font(t.font.control).color(p.muted);
    let count = if log.lines == 1 { "1 line".to_owned() } else { format!("{} lines", log.lines) };
    let left = vec![word(says.to_owned(), "log-state"), word(count, "log-count"), word("stdout + stderr".to_owned(), "log-streams")];
    let right = match (log.live, log.following) {
        (true, true) => Some(word("following output".to_owned(), "log-following")),
        (_, false) => Some(
            button(row().key("log-end").label("Jump to the end of the output").hover_group())
                .on_press(|s: &mut WindowShell, tx: &mut Tx| s.session_mut().jump_log_end(tx))
                .child(text("Jump to end").font(t.font.control).color(p.accent)),
        ),
        (false, true) => None,
    };
    row()
        .key("run-log-foot")
        .w_full()
        .px(t.space.lg)
        .py(t.space.sm)
        .gap(t.space.sm)
        .center_y()
        .child(el().size(size::ROW_DOT, size::ROW_DOT).radius(radii::PILL).fill(ink))
        .child(facts(left, t.space.sm, t))
        .child(el().grow(size::FILL))
        .children(right)
}
