//! The conversations held in an automation's workspace: their count on its row in the tab, and their section of its overview,
//! the older ones at rest folded.

use crate::WindowShell;
use ccm_domain::SessionRow;
use ccm_domain::backend::automations::AutomationView;
use ccm_domain::workers::WorkerTally;
use rune::{El, el, row, text};

use super::super::parts::{dot, giving_way, glyph, hairline, name_text, provider_glyph};
use super::super::workers::{active, row_count};
use super::run::question;
use super::{BETWEEN, caption, fold_line, line, note, section_control};
use crate::list::automations::folded;
use crate::list::filter::last_turn_ms;
use crate::state::{State, display_name, row_model_name};
use crate::tokens::glyphs::{MESSAGE, PLUS, Status};
use crate::tokens::{Theme, Tone, runs, size};

/// The count on an automation's row, worded and coloured as a session's workers are.
pub(super) fn count(tally: &WorkerTally, t: &Theme) -> El {
    let ink = t.p.worker_count(active(tally), tally.waiting);
    row()
        .key("chats-count")
        .label(format!("Workspace sessions: {} of {} active", active(tally), tally.total))
        .gap(t.space.xs)
        .center_y()
        .child(glyph(&MESSAGE, size::META_ICON).color(ink))
        .child(text(row_count(tally)).key("chats-count-value").font(t.font.caption).color(ink))
}

pub(super) fn section(s: &State, a: &AutomationView, t: &Theme) -> El {
    let chats = s.automation_chats(&a.id);
    let says = if chats.is_empty() { "WORKSPACE SESSIONS".to_owned() } else { format!("WORKSPACE SESSIONS ({})", chats.len()) };
    let new = section_control("chats-new", "New session in its workspace".to_owned(), false, t)
        .on_press(|w: &mut WindowShell| w.session_mut().new_chat())
        .child(glyph(&PLUS, size::META_ICON).color(t.p.muted))
        .child(text("New session").key("value").font(t.font.control).color(t.p.text));
    let list = super::section("chats", caption(says, "chats-caption", t), new, t);
    if chats.is_empty() {
        return list.child(note("chats-note", "No workspace sessions yet".to_owned(), Tone::Muted, t));
    }
    let (shown, older) = folded(chats, |r| matches!(s.row_status(r), Status::Idle | Status::Offline));
    let mut lines: Vec<El> = shown.into_iter().map(|r| chat(s, r, t)).collect();
    if !older.is_empty() {
        let open = s.older_chats_open();
        let says = if older.len() == 1 { "1 older session".to_owned() } else { format!("{} older sessions", older.len()) };
        lines.push(fold_line("chats-older".to_owned(), says, open, t).on_press(|w: &mut WindowShell| w.session_mut().fold_older_chats()));
        if open {
            lines.extend(older.into_iter().map(|r| chat(s, r, t)));
        }
    }
    lines.into_iter().fold(list, |list, line| list.child(line).child(hairline(t)))
}

/// What a conversation does now, else the prompt it was last sent.
fn doing(s: &State, r: &SessionRow, status: Status, prompt: Option<String>) -> Option<String> {
    let now = match status {
        Status::Waiting => question(s, &r.id).map(|asks| format!("“{asks}”")),
        Status::Running | Status::Background => s.chat_step(r),
        Status::Unread | Status::Idle | Status::Offline => None,
    };
    now.or(prompt)
}

fn chat(s: &State, r: &SessionRow, t: &Theme) -> El {
    let p = t.p;
    let status = s.row_status(r);
    let (name, prompt) = display_name(r, s.data().meta.sessions.get(r.id.as_str()));
    let mark = dot(status, runs::DOT, t);
    let (mark, tone) = match status {
        Status::Idle => (mark.fill(p.muted), Tone::Muted),
        Status::Offline => (mark, Tone::Muted),
        Status::Waiting => (mark, Tone::Warning),
        Status::Running | Status::Background | Status::Unread => (mark, Tone::Accent),
    };
    let title = giving_way(name_text(name.clone(), "chat-name", t.font.item), &name, t).color(p.text);
    let rest = match doing(s, r, status, prompt) {
        Some(says) => name_text(format!("› {says}"), "chat-doing", t.font.control).min_w(t.min_text_w()).color(p.muted),
        None => el(),
    };
    let says = row().grow(size::FILL).min_w(size::ZERO).gap(t.space.md).center_y().child(title).child(rest.grow(size::FILL));
    let when = s.with_clock(|clock| clock.ago(last_turn_ms(r)));
    let facts = row_model_name(s.data(), r).map_or_else(|| when.clone(), |model| format!("{when} {BETWEEN} {model}"));
    let id = r.id.clone();
    line(format!("chat:{}", r.id), name, mark, t)
        .on_press(move |s: &mut WindowShell| s.session_mut().open_from_page(&id))
        .child(provider_glyph(r.provider, size::TOOL_ICON, tone, t))
        .child(says)
        .child(text(facts).key("chat-facts").font(t.font.control).color(p.muted))
}
