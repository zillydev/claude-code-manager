//! What hangs under an automation's header: the conversations held in its workspace, and how it is set up.

use ccm_domain::{MachineId, SessionRow};
use rune::text::measure;
use rune::{El, Tx, col, el, row, text};

use super::super::details::{fact, hung_under};
use super::super::parts::{button, filled_button, glyph, hairline, menu_surface, name_text, padded_scrolling, provider_glyph};
use super::super::sessions::key_hints;
use super::{BETWEEN, HEADER};
use crate::list::automations::span;
use crate::list::filter::last_turn_ms;
use crate::list::paths::abbreviate;
use crate::state::automations::{SESSIONS_POPOVER, chat_key, on_chats_key};
use crate::state::{State, display_name, keys, row_model_label, row_tokens_label};
use crate::tokens::glyphs::MESSAGE;
use crate::tokens::{Theme, Tone, ems, radii, size};

const LEGEND: [(&str, &str); 3] = [("↑↓", "navigate"), ("↵", "open"), ("Esc", "close")];

pub(in crate::views) fn chats(s: &State, t: &Theme) -> Option<El> {
    let page = s.automation_page()?;
    let chats = s.automation_chats(page.automation());
    let cursor = s.chat_cursor().min(chats.len().saturating_sub(1));
    let head = row()
        .w_full()
        .px(t.space.md)
        .py(t.space.sm)
        .gap(t.space.sm)
        .center_y()
        .child(glyph(&MESSAGE, size::META_ICON).color(t.p.accent))
        .child(text("Workspace sessions").key("chats-title").font(t.font.control_strong).color(t.p.text))
        .child(el().grow(size::FILL))
        .child(filled_button("chats-new", "+ New session", Tone::Accent, t).on_press(State::new_chat));
    let rows = if chats.is_empty() {
        let says = "No conversation yet. A new one starts in its workspace.";
        vec![col().w_full().padding(t.space.md).child(text(says).key("chats-empty").wrap().font(t.font.control).color(t.p.muted))]
    } else {
        chats.into_iter().enumerate().map(|(at, r)| chat(s, r, at, at == cursor, t)).collect()
    };
    let list = padded_scrolling(col().key("chats-rows").w_full().shrink().min_h(size::ZERO).children(rows), t);
    let foot = row().w_full().px(t.space.md).py(t.space.xs + t.space.xxs).child(key_hints("chats-keys", &LEGEND, t));
    let surface = col().key(SESSIONS_POPOVER).role("dialog").label("Workspace sessions").w(size::MENU_MAX_W).shrink().min_h(size::ZERO);
    let surface = menu_surface(surface, t)
        .py(size::ZERO)
        .on_key_preview(on_chats_key)
        .child(head)
        .child(hairline(t))
        .child(list.max_h(t.em(ems::PICKER_LIST)))
        .child(hairline(t))
        .child(foot);
    Some(hung_under(HEADER, "chats-hang", surface))
}

fn chat(s: &State, r: &SessionRow, at: usize, lit: bool, t: &Theme) -> El {
    let (name, prompt) = display_name(r, s.data().meta.sessions.get(r.id.as_str()));
    let muted = t.p.muted_on(lit);
    let when = text(s.with_clock(|clock| clock.ago(last_turn_ms(r)))).key("chat-when").font(t.font.caption).color(muted);
    let title = name_text(name.clone(), "chat-name", t.font.item).color(t.p.text);
    let head = row().w_full().gap(t.space.sm).center_y().child(title).child(el().grow(size::FILL)).child(when);
    let asked = prompt.map(|p| name_text(format!("› {p}"), "chat-prompt", t.font.detail).w_full().color(muted));
    let context = s.live_context(&r.id).unwrap_or(r.total_tokens);
    let facts: Vec<String> = row_model_label(s.data(), r).into_iter().chain([row_tokens_label(context)]).collect();
    let facts = name_text(facts.join(&format!(" {BETWEEN} ")), "chat-facts", t.font.caption).color(muted);
    let lines = col().grow(size::FILL).min_w(size::ZERO).gap(t.space.xxs).child(head).children(asked).child(facts);
    let mark = row().h(t.font.item.line_height).center_y().child(provider_glyph(r.provider, size::TOOL_ICON, Tone::Accent, t));
    let id = r.id.clone();
    let line = button(row().key(chat_key(at)).label(name).w_full().px(t.space.md).py(t.space.sm).gap(t.space.sm))
        .role("menuitem")
        .preserve_focus_on_press(true)
        .hover_fill(t.p.hover)
        .on_press(move |s: &mut State, _tx: &mut Tx| s.open_from_page(&id))
        .child(mark)
        .child(lines);
    if lit { line.fill(t.p.highlight) } else { line }
}

pub(in crate::views) fn details(s: &State, t: &Theme) -> Option<El> {
    let id = s.automation_page()?.automation();
    let a = s.data().automations.get(id)?;
    let w = s.data().projects.workspace(id);
    let p = t.p;
    let plain = |says: String| text(says).wrap().w_full().font(t.font.control).color(p.text);
    let mono = |says: String| {
        text(says).wrap_anywhere().w_full().selectable(true).selection_color(p.text_selection).font(t.font.mono_control).color(p.text)
    };
    let mut lines = vec![("automation", mono(id.to_owned()).key("details-automation"))];
    if let Some(w) = w {
        lines.push(("folder", mono(abbreviate(&w.path, s.data().home_of(&MachineId::Local)))));
    }
    if let Some(c) = &a.applied {
        lines.push(("command", mono(c.command.join(" ")).key("details-command")));
        let schedule = if c.schedule.is_empty() { "Manual runs only".to_owned() } else { c.schedule.join("\n") };
        lines.push(("schedule", plain(schedule)));
        if !c.schedule.is_empty() {
            let missed = match (c.skips_missed, c.max_lateness_ms) {
                (true, _) => "skipped".to_owned(),
                (false, Some(late)) => format!("the latest runs once, up to {} late", span(late)),
                (false, None) => "the latest runs once".to_owned(),
            };
            lines.push(("missed slots", plain(missed)));
        }
        let overlap = if c.cancels_previous { "cancels the run before it" } else { "skipped while a run is going" };
        lines.push(("overlap", plain(overlap.to_owned())));
        lines.push(("time limit", plain(format!("{} an attempt, not counting your answers", span(c.timeout_ms)))));
        let retries = if c.retries == 0 { "none".to_owned() } else { format!("{}, {} apart", c.retries, span(c.retry_delay_ms)) };
        lines.push(("retries", plain(retries)));
        lines.extend(c.stale_after_ms.map(|after| ("stale after", plain(format!("{} with no success", span(after))))));
    }
    let last = a.last_success_ms.map_or_else(|| "never".to_owned(), |at| s.with_clock(|clock| clock.moment(at)));
    lines.push(("last success", plain(last)));
    let label_w = lines.iter().map(|(label, _)| measure(label, &[], t.font.control, None).0).fold(size::ZERO, f32::max);
    let lines = lines.into_iter().map(|(label, value)| fact(label, value, label_w, t));
    let panel = col().w_full().px(t.space.lg).py(t.space.md).gap(t.space.xs).children(lines);
    let surface =
        col().key("automation-details-panel").role("dialog").label("Automation details").w(size::MENU_MAX_W + size::HEADING_MIN_W / 2.0);
    let surface = menu_surface(surface, t).py(size::ZERO).radius(radii::CARD).on_key_preview(keys::on_preview).child(panel);
    Some(hung_under(HEADER, "automation-details-hang", surface))
}
