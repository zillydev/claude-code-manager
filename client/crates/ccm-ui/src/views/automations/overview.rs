//! An automation's overview: its actions, a card for each thing it needs (or how far a new one is from its schedule), when
//! it runs and where, and its runs, the quiet ones folded.

use ccm_domain::backend::automations::{AutomationView, RunStatus, RunView};
use ccm_domain::{MachineId, SessionId, SessionRow};
use rune::{El, Span, col, el, rich, row, text};

use super::super::header;
use super::super::parts::{button, choice, filled_button, giving_way, glyph, hairline, name_text, padded_scrolling, text_button};
use super::{BETWEEN, action, bar, blocks, caption, facts, more, run_name, section_gap, status_pill, title};
use crate::list::automations::{
    Asker, Line, Need, RunFilter, Setup, Start, needs, policy, quiet_says, run_facts, run_says, script, sessions, setup, span, starts,
};
use crate::list::paths::abbreviate;
use crate::state::automations::Page;
use crate::state::{Menu, State};
use crate::tokens::glyphs::chat::CHEVRON_DOWN;
use crate::tokens::glyphs::{ARROW_RIGHT, CHECK, CHEVRON_RIGHT, CLOSE, PAUSE, PLAY};
use crate::tokens::{Theme, Tone, radii, runs, size};

pub(super) fn overview(s: &State, id: &str, t: &Theme) -> El {
    let Some(a) = s.data().automations.get(id) else {
        let says = if s.data().versions.automations == 0 { "Reading the automation…" } else { "This automation is gone." };
        return col().center().child(text(says).key("automation-gone").font(t.font.control).color(t.p.muted));
    };
    let mut children = cards(s, a, t);
    children.push(setup_card(s, a, t));
    children.push(section_gap());
    children.push(runs_list(s, a, t));
    let body = padded_scrolling(col().key("automation-overview").w_full().grow(size::FILL).min_h(size::ZERO).child(blocks(children, t)), t);
    col().child(head(s, a, t)).child(hairline(t)).child(body)
}

fn head(s: &State, a: &AutomationView, t: &Theme) -> El {
    let free = !s.automation_busy(&a.id);
    let run = {
        let id = a.id.clone();
        let start = starts(a);
        let can = free && start.is_some();
        let help = match start {
            Some(Start::Replaces) => "Cancel the run under way, then run it once",
            None if a.active.is_some() => "A run is under way",
            _ => "Run it once now, whether or not it is paused",
        };
        let b = action("automation-run", help, Some(&PLAY), "Run now", can, t);
        if can { b.on_press(move |s: &mut State| s.run_now(&id)) } else { b }
    };
    let turn = a.applied.is_some().then(|| {
        let (says, icon, help, to) = match (a.enabled, a.ever_enabled) {
            (true, _) => ("Pause", &PAUSE, "Start nothing new; a run under way finishes", false),
            (false, true) => ("Resume", &PLAY, "Follow the schedule again from now", true),
            (false, false) => ("Enable", &PLAY, "Follow the schedule from now", true),
        };
        let id = a.id.clone();
        let b = action("automation-turn", help, Some(icon), says, free, t);
        if free { b.on_press(move |s: &mut State| s.enable_automation(&id, to)) } else { b }
    });
    let chats = format!("Sessions {BETWEEN} {}", s.automation_chats(&a.id).len());
    let chats = popover_button("automation-chats", "The conversations in its workspace", &chats, s.chats_open(), t);
    let details = popover_button("automation-details", "How it is set up", "Details", s.automation_details_open(), t);
    let mut actions = vec![run];
    actions.extend(turn);
    actions.push(chats.on_press(State::toggle_chats));
    actions.push(details.on_press(State::toggle_automation_details));
    actions.push(more(s, t));
    bar(title(&s.automation_name(&a.id), t.font.name, true, t), actions, t)
}

/// A card: its dot, what it says over a quieter line, and what to do about it.
fn card(key: &str, tone: Tone, lead: &str, after: Option<String>, under: &str, does: Option<El>, t: &Theme) -> El {
    let ink = t.p.tone(tone);
    let mut says = lead.to_owned();
    if let Some(after) = after {
        says.push_str(&format!("  {BETWEEN}  {after}"));
    }
    let spans = vec![Span::new(0, lead.len()).weight(crate::tokens::typography::SEMIBOLD)];
    let title = rich(says, spans).key("need-title").wrap().w_full().font(t.font.item).color(t.p.text);
    let under = text(under.to_owned()).key("need-under").wrap().w_full().font(t.font.control).color(t.p.muted);
    let lines = col().grow(size::FILL).min_w(size::ZERO).gap(t.space.xs).child(title).child(under);
    let plain = tone == Tone::Muted;
    let (fill, edge) = if plain { (t.p.surface, t.p.border) } else { (t.p.tag_fill(ink), t.p.tag_border(ink)) };
    row()
        .key(key)
        .role("status")
        .w_full()
        .px(t.space.lg)
        .py(t.space.md)
        .gap(t.space.md)
        .center_y()
        .radius(radii::CARD)
        .fill(fill)
        .border(size::BORDER, edge)
        .child(el().size(runs::DOT, runs::DOT).radius(radii::PILL).fill(ink))
        .child(lines)
        .children(does)
}

fn view_run(a: &AutomationView, run: &RunView, t: &Theme) -> El {
    let (automation, id) = (a.id.clone(), run.id.clone());
    forward("need-run", "View run", t).on_press(move |s: &mut State| s.open_run(&automation, &id))
}

/// A main action that leads somewhere: `Open session →`.
pub(super) fn forward(key: &str, says: &str, t: &Theme) -> El {
    let shape = row().key(key).label(says).px(t.space.md).py(t.space.xs + t.space.xxs).gap(t.space.xs).center_y().radius(radii::CONTROL);
    button(shape.fill(t.p.accent_emphasis))
        .hover_fill(t.p.accent_emphasis_hover)
        .child(text(says.to_owned()).font(t.font.control).color(t.p.on_accent))
        .child(glyph(&ARROW_RIGHT, size::META_ICON).color(t.p.on_accent))
}

fn need(s: &State, a: &AutomationView, need: Need<'_>, t: &Theme) -> El {
    let ago = |at| s.with_clock(|clock| clock.ago(at));
    let id = a.id.clone();
    match need {
        Need::Answer(Asker::Session(row)) => asks_alone(s, a, row, t),
        Need::Answer(Asker::Run(run)) => {
            let spawned = run.sessions().count();
            let under = format!("started {} ago {BETWEEN} spawned {}", ago(run.due_ms()), sessions(spawned));
            let summary = run.last_attempt().and_then(|a| a.summary.clone());
            let asking = asking(s, run);
            let does = match asking {
                Some(session) => {
                    let page = Page::Run { automation: id, run: run.id.clone(), attempt: None };
                    answer(page, session, t)
                }
                None => view_run(a, run, t),
            };
            let lead = format!("{} is waiting on your answer", run_name(Some(run.number)));
            card("need-waiting", Tone::Warning, &lead, summary, &under, Some(does), t)
        }
        Need::StuckCancel(run) => {
            let lead = format!("{} cannot be canceled", run_name(Some(run.number)));
            let under = "Some of its processes are still going, so nothing new starts until they end.";
            card("need-stuck", Tone::Danger, &lead, None, under, Some(view_run(a, run, t)), t)
        }
        Need::Clock => {
            let under = "Its schedule is marked ahead of this Mac’s clock, so nothing starts. Accept the clock to go on from now.";
            let accept = filled_button("need-clock-accept", "Accept the clock", Tone::Accent, t);
            let accept = accept.on_press(move |s: &mut State| s.enable_automation(&id, true));
            card("need-clock", Tone::Danger, "Clock error", None, under, Some(accept), t)
        }
        Need::Unopened(run) => {
            let failed = run.status == RunStatus::Failed;
            let (key, tone) = if failed { ("need-failed", Tone::Danger) } else { ("need-attention", Tone::Accent) };
            let lead = format!("{} {}", run_name(Some(run.number)), if failed { "failed" } else { "has something for you" });
            let tried = match run.attempts.len() {
                0 | 1 => String::new(),
                n => format!(" {BETWEEN} tried {n} times"),
            };
            let under = format!("{} ago{tried}", ago(run.at_ms));
            card(key, tone, &lead, Some(run_says(run)), &under, Some(view_run(a, run, t)), t)
        }
        Need::Stale => {
            let allowed = a.applied.as_ref().and_then(|c| c.stale_after_ms).map(span).unwrap_or_default();
            let last =
                a.last_success_ms.map_or_else(|| "It never succeeded.".to_owned(), |at| format!("It last succeeded {} ago.", ago(at)));
            card("need-stale", Tone::Warning, &format!("No success in {allowed}"), None, &last, None, t)
        }
    }
}

fn answer(page: Page, session: SessionId, t: &Theme) -> El {
    forward("need-answer", "Open session", t).on_press(move |s: &mut State| s.answer(page.clone(), &session))
}

/// The card of a session that asks with no run waiting for it.
fn asks_alone(s: &State, a: &AutomationView, row: &SessionRow, t: &Theme) -> El {
    let automation = a.id.clone();
    let (page, lead, under) = match row.automation.as_ref().and_then(|of| of.run.as_ref()) {
        Some(of) => {
            let ended = s.data().run(&a.id, &of.id).filter(|run| run.status.settled()).map(|run| run.at_ms);
            let under = match ended {
                Some(at) => format!("its script ended {} ago {BETWEEN} the session is still open", s.with_clock(|clock| clock.ago(at))),
                None => "a session it started is still open".to_owned(),
            };
            let page = Page::Run { automation, run: of.id.clone(), attempt: Some(of.attempt) };
            (page, format!("{} is waiting on your answer", run_name(Some(of.number))), under)
        }
        None => {
            let page = Page::Overview { automation };
            (page, "A session is waiting on your answer".to_owned(), "in the automation’s workspace".to_owned())
        }
    };
    let does = answer(page, row.id.clone(), t);
    card(&format!("need-waiting:{}", row.id), Tone::Warning, &lead, Some(s.data().name_of(&row.id)), &under, Some(does), t)
}

/// The run's session that asks something, else its last.
fn asking(s: &State, run: &RunView) -> Option<SessionId> {
    let latest = run.last_attempt()?;
    let listed = || latest.sessions.iter().filter(|id| s.data().row(id).is_some());
    let waits = |id: &&SessionId| s.data().row(id).is_some_and(|r| s.own_status(r) == crate::tokens::glyphs::Status::Waiting);
    listed().find(waits).or_else(|| listed().next_back()).cloned()
}

/// A card per need, the most pressing first; with none, what a new automation waits for.
fn cards(s: &State, a: &AutomationView, t: &Theme) -> Vec<El> {
    let needs = needs(a, &s.automation_asks());
    let id = a.id.clone();
    if needs.is_empty() {
        let card = match setup(a) {
            Some(Setup::Draft) => {
                let chat = filled_button("setup-chat", "Open chat", Tone::Accent, t);
                let chat = chat.on_press(move |s: &mut State| s.open_setup_chat(&id));
                let under = "Its chat writes the script and the schedule with you, then applies them.";
                card("setup-draft", Tone::Muted, "Not scheduled yet", None, under, Some(chat), t)
            }
            Some(Setup::Ready) => {
                let enable = filled_button("setup-enable", "Enable", Tone::Accent, t);
                let enable = enable.on_press(move |s: &mut State| s.enable_automation(&id, true));
                let under = "Try it with Run now, then enable it to follow its schedule.";
                card("setup-ready", Tone::Accent, "Ready to enable", None, under, Some(enable), t)
            }
            None => return Vec::new(),
        };
        return vec![card];
    }
    // No other place lists a question, so each keeps its card.
    let shown = runs::NEEDS_SHOWN.max(needs.iter().filter(|need| matches!(need, Need::Answer(_))).count());
    let more = needs.len().saturating_sub(shown);
    let mut cards: Vec<El> = needs.into_iter().take(shown).map(|n| need(s, a, n, t)).collect();
    if more > 0 {
        let says = format!("and {more} more unopened below");
        cards.push(text(says).key("needs-more").font(t.font.control).color(t.p.muted));
    }
    cards
}

/// One line of the setup card: its dim label, right-aligned in a column, before its value.
fn setup_line(label: &str, value: El, t: &Theme) -> El {
    let label = row().w(runs::LABEL_W).justify_end().child(text(label.to_owned()).font(t.font.control).color(t.p.muted));
    row().w_full().gap(t.space.md).items_baseline().child(label).child(value.grow(size::FILL).min_w(size::ZERO))
}

fn setup_card(s: &State, a: &AutomationView, t: &Theme) -> El {
    let p = t.p;
    let says = |says: String, ink| text(says).font(t.font.item).color(ink);
    let when = match &a.applied {
        None => says("none until automation.toml is applied".to_owned(), p.muted),
        Some(applied) => {
            let sentence = if applied.schedule.is_empty() { "Manual runs only".to_owned() } else { applied.schedule.join(", ") };
            let mut line = vec![says(sentence, p.text)];
            line.extend(policy(applied).into_iter().map(|fact| says(fact, p.muted)));
            if let Some(at) = a.next_ms.filter(|_| a.enabled) {
                let next = s.with_clock(|clock| (clock.next(at), clock.time(at)));
                let next = if next.0 == next.1 { format!("next at {}", next.0) } else { format!("next in {}", next.0) };
                line.push(says(next, p.text));
            } else if !a.enabled && a.ever_enabled {
                line.push(says("paused".to_owned(), p.warning));
            }
            facts(line, t.space.sm, t).flex_wrap()
        }
    };
    let doc = &s.data().projects;
    let w = doc.workspace(&a.id);
    let folder = w.map(|w| abbreviate(&w.path, s.data().home_of(&MachineId::Local))).unwrap_or_default();
    let mono = |says: String| text(says).shrink().truncate_middle().min_w(t.min_text_w()).font(t.font.mono_control).color(p.text);
    let mut place = row().shrink().min_w(size::ZERO).gap(t.space.xs).center_y().child(mono(folder).key("workspace-folder"));
    if let Some(repo) = w.and_then(|w| doc.repo_of(w)) {
        let linked = format!("(linked: {})", repo.name);
        let (from, to) = ("(linked: ".len(), linked.len() - 1);
        place = place.child(rich(linked, vec![Span::new(from, to).color(p.accent)]).key("workspace-repo").font(t.font.item).color(p.muted));
    }
    let mut at = vec![place];
    at.extend(a.applied.as_ref().map(|applied| {
        giving_way(text(script(&applied.command).to_owned()), "", t).key("workspace-script").font(t.font.mono_control).color(p.text)
    }));
    let zed = text_button("automation-zed", "Open in Zed", t).on_press(State::open_automation_in_zed);
    let mut lines = col().grow(size::FILL).min_w(size::ZERO).gap(t.space.md);
    lines = lines.child(setup_line("schedule", when, t)).child(setup_line("workspace", facts(at, t.space.sm, t), t));
    if a.unapplied_edits {
        let drift = "automation.toml has edits that are not applied, so runs still follow the last applied one.";
        let drift = text(drift).key("automation-drift").wrap().w_full().font(t.font.control).color(p.warning);
        lines = lines.child(setup_line("edits", drift, t));
    }
    row()
        .key("automation-setup")
        .w_full()
        .px(t.space.lg)
        .py(t.space.lg)
        .gap(t.space.lg)
        .center_y()
        .radius(radii::CARD)
        .fill(p.surface)
        .border(size::BORDER, p.border)
        .child(lines)
        .child(zed)
}

fn runs_list(s: &State, a: &AutomationView, t: &Theme) -> El {
    let all = s.data().listed_runs(&a.id);
    let (shown, lines) = s.run_lines(&all);
    let known = s.data().runs_of(&a.id);
    let filter = s.automations.filter;
    let set = filter != RunFilter::All;
    let ink = if set { t.p.accent } else { t.p.text };
    let trigger = row().key(Menu::Runs.anchor()).label(format!("Runs shown: {}", filter.label())).px(t.space.sm).py(t.space.xs);
    let trigger = button(trigger.gap(t.space.xs).center_y().radius(radii::CONTROL))
        .border(size::BORDER, if set { t.p.accent } else { t.p.border })
        .hover_fill(t.p.hover)
        .on_press(|s: &mut State| s.open_menu(Menu::Runs))
        .child(text(filter.label()).key("value").font(t.font.control).color(ink))
        .child(glyph(&CHEVRON_DOWN, size::META_ICON).color(t.p.muted));
    let head = row().w_full().pb(t.space.sm).center_y().child(caption("RUNS".to_owned(), "runs-caption", t));
    let mut list = col().key("runs").w_full().child(head.child(el().grow(size::FILL)).child(trigger)).child(hairline(t));
    for line in lines {
        let el = match line {
            Line::Run(at) => run_line(s, a, shown[at], t),
            Line::Quiet { first, count, open } => quiet_line(s, &shown[first..first + count], open, t),
        };
        list = list.child(el).child(hairline(t));
    }
    let note = if let Some(why) = known.and_then(|r| r.error.as_ref()) {
        Some((format!("Can’t read its runs: {why}"), t.p.warning))
    } else if !shown.is_empty() {
        None
    } else if known.is_none_or(|r| !r.loaded) {
        Some(("Reading its runs…".to_owned(), t.p.muted))
    } else if all.is_empty() {
        Some(("No runs yet.".to_owned(), t.p.muted))
    } else {
        Some((format!("No run listed is {}.", filter.label().to_lowercase()), t.p.muted))
    };
    list = list.children(note.map(|(says, ink)| {
        let says = text(says).key("runs-note").wrap().w_full().font(t.font.control).color(ink);
        col().w_full().py(t.space.md).child(says)
    }));
    let older = known.is_some_and(|r| r.more);
    list.children(older.then(|| {
        row().w_full().pt(t.space.md).child(choice("runs-older", "Show older runs", Tone::Text, false, t).on_press(State::older_runs))
    }))
}

/// A run's mark: a dot in its colour while it needs or does something, a check once what it said was opened, a speck when it
/// had nothing to say, a ring when it never ran.
fn mark(status: RunStatus, unopened: bool, t: &Theme) -> El {
    let p = t.p;
    let dot = |edge: f32, ink| el().size(edge, edge).radius(radii::PILL).fill(ink);
    let mark = match status {
        RunStatus::Waiting | RunStatus::Retrying => dot(runs::DOT, p.warning),
        RunStatus::Failed => dot(runs::DOT, p.danger),
        RunStatus::Pending | RunStatus::Running | RunStatus::Settling | RunStatus::Canceling => dot(runs::DOT, p.working),
        RunStatus::Quiet => dot(runs::SMALL_DOT, p.muted),
        RunStatus::Attention if unopened => dot(runs::DOT, p.accent),
        RunStatus::Attention => glyph(&CHECK, size::META_ICON).color(p.muted),
        RunStatus::Canceled => glyph(&CLOSE, size::CHECKBOX_ICON).color(p.muted),
        RunStatus::Missed | RunStatus::Skipped => el().size(runs::RING, runs::RING).radius(radii::PILL).border(size::RING, p.muted),
    };
    row().w(runs::MARK_W).center().child(mark)
}

/// A header button that holds its popover's tint while it is open.
fn popover_button(key: &str, label: &str, says: &str, open: bool, t: &Theme) -> El {
    let b = header::bordered(key, label, None, says, open, t);
    if open { b.fill(t.p.tag_fill(t.p.accent)) } else { b }
}

fn line(t: &Theme) -> El {
    row().w_full().py(t.space.sm + t.space.xxs).gap(t.space.sm).center_y()
}

fn run_line(s: &State, a: &AutomationView, run: &RunView, t: &Theme) -> El {
    let p = t.p;
    let quiet = matches!(run.status, RunStatus::Quiet | RunStatus::Missed | RunStatus::Skipped | RunStatus::Canceled);
    let ink = if quiet { p.muted } else { p.text };
    let (due, right) = s.with_clock(|clock| (clock.moment(run.due_ms()), run_facts(run, clock.now_ms)));
    let due = text(due.clone()).key("run-due").font(t.font.mono_control).color(ink);
    let (automation, id) = (a.id.clone(), run.id.clone());
    let label = format!("{}: {}", run_name(Some(run.number)), run.status.label());
    button(line(t).key(format!("run:{}", run.id)).label(label))
        .hover_fill(p.surface)
        .on_press(move |s: &mut State| s.open_run(&automation, &id))
        .child(mark(run.status, a.unresolved.iter().any(|r| r.id == run.id), t))
        .child(row().w(runs::DUE_W).child(due))
        .child(row().w(runs::STATUS_W).child(status_pill(run.status, t)))
        .child(name_text(run_says(run), "run-says", t.font.item).grow(size::FILL).min_w(size::ZERO).color(ink))
        .child(text(right).key("run-facts").font(t.font.control).color(p.muted))
}

fn quiet_line(s: &State, folded: &[&RunView], open: bool, t: &Theme) -> El {
    let newest = folded.first().map_or(0, |r| r.number);
    let (says, right) = s.with_clock(|clock| quiet_says(folded, clock));
    let chevron = glyph(if open { &CHEVRON_DOWN } else { &CHEVRON_RIGHT }, size::META_ICON).color(t.p.muted);
    button(line(t).key(format!("quiet:{newest}")).label(says.clone()))
        .hover_fill(t.p.surface)
        .on_press(move |s: &mut State| s.fold_runs(newest))
        .child(row().w(runs::MARK_W).center().child(chevron))
        .child(name_text(says, "quiet-says", t.font.item).grow(size::FILL).min_w(size::ZERO).color(t.p.muted))
        .child(text(right).key("run-facts").font(t.font.control).color(t.p.muted))
}
