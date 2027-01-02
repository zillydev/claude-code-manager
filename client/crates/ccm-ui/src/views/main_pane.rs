//! The main pane on the canvas: the notices a refused link, a failed command, a refused archive or a failed Open in Zed left, then an attached worker's path to
//! what spawned it, the open session's header bar, its find bar and banners over the reading column its transcript draws in and the chat dock under it, a new
//! session's bar over its start screen (or, once its first prompt went, its live transcript and dock), or the empty
//! state when no session is open. An automation's page takes the pane whole, and a session of one names it above. A new workspace's start screen stands there until its first send.

use crate::WindowShell;
use rune::{El, Tx, col, row, text};

use super::parts::{choice, dot, glyph, hairline, notice};
use super::{automations, chat, header, lineage, transcript};
use crate::list::registry::Label;
use crate::state::State;
use crate::state::projects::NoStart;
use crate::state::sidebar::Tab;
use crate::tokens::glyphs::{SESSIONS, Status};
use crate::tokens::{Theme, Tone, size};

pub(super) fn main(root: &crate::WindowShell, t: &Theme) -> El {
    let s = root.session();
    let mut pane = col().key("main").grow(size::FILL).min_w(size::ZERO).h_full().fill(t.p.bg);
    let refused = s.refused_start().map(|(p, why)| {
        let is = match why {
            NoStart::KnowledgeBase => "a knowledge base",
            NoStart::Archived => "archived",
        };
        let says = format!("{} is {is}, so no session starts there.", p.name().name);
        let id = p.id().to_owned();
        let moving = s.moving(p.id());
        let working =
            moving.map(|says| row().gap(t.space.sm).center_y().child(dot(Status::Running, size::ROW_DOT, t)).child(quiet(says, t)));
        let back = (why == NoStart::Archived && working.is_none()).then(|| {
            let back = choice("archived-unarchive", "Unarchive", Tone::Text, true, t);
            back.on_press(move |s: &mut WindowShell| s.session_mut().unarchive_project(&id))
        });
        notice("start-refused", &says, Tone::Warning, Some(|w: &mut WindowShell| w.session_mut().dismiss_refused_start()), t)
            .children(back)
            .children(working)
    });
    let report = s.project_report().map(|r| {
        let tone = if r.failed { Tone::Danger } else { Tone::Warning };
        notice("project-report", &r.text, tone, Some(|w: &mut WindowShell| w.session_mut().dismiss_project_report()), t)
    });
    let notices: Vec<El> = [
        refused,
        report,
        s.link_refused().map(|why| {
            notice(
                "deep-link",
                &format!("Link refused: {why}"),
                Tone::Warning,
                Some(|w: &mut WindowShell| w.session_mut().dismiss_link()),
                t,
            )
        }),
        s.load_error().map(|failure| notice("load-error", &failure.to_string(), Tone::Danger, None, t)),
        s.archive_error().map(|failure| {
            notice("archive-error", &failure.error, Tone::Warning, Some(|w: &mut WindowShell| w.session_mut().dismiss_archive_error()), t)
        }),
        s.zed_error().map(|failure| {
            notice("zed-error", &failure.error, Tone::Danger, Some(|w: &mut WindowShell| w.session_mut().dismiss_zed_error()), t)
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !notices.is_empty() {
        // Each notice inset `mx-4 mt-2`, so the first one's border clears the window's top edge.
        pane = pane.child(col().key("notices").w_full().px(t.space.lg).pt(t.space.sm).gap(t.space.sm).children(notices));
    }
    if let Some(page) = s.automation_page() {
        return pane.child(automations::page(s, page, t));
    }
    let pane = match automations::crumb(s, t) {
        Some(crumb) => pane.child(crumb).child(hairline(t)),
        None => pane,
    };
    match (s.active(), s.fresh_session()) {
        (Some(r), _) => {
            let pane = match lineage::banner(s, t) {
                Some(banner) => pane.child(banner).child(hairline(t)),
                None => pane,
            };
            let pane = pane.child(header::header(s, r, t)).child(hairline(t));
            let pane = match transcript::find_bar::bar(s, t) {
                Some(bar) => pane.child(bar).child(hairline(t)),
                None => pane,
            };
            pane.children(transcript::banners::banners(s, t)).child(below_header(transcript::transcript(s, t), root, t))
        }
        (None, Some(cwd)) => {
            let provider = s.chat_provider().unwrap_or(s.config().ui.default_new_provider);
            let project = s.folder_label(&s.active_machine(), cwd);
            let pane = pane.child(header::fresh(s, provider, &project, t)).child(hairline(t));
            match chat::start(root, t) {
                Some(start) => pane.child(chat_body(t).child(start)),
                None => pane.child(below_header(transcript::transcript(s, t), root, t)),
            }
        }
        (None, None) => match (&s.chat.lazy, chat::lazy_start(root, t)) {
            (Some(_), Some(start)) => {
                let provider = s.chat_provider().unwrap_or(s.config().ui.default_new_provider);
                let project = Label { untitled: true, ..Label::plain(s.lazy_says().unwrap_or_default().0) };
                pane.child(header::fresh(s, provider, &project, t)).child(hairline(t)).child(chat_body(t).child(start))
            }
            _ => pane.child(empty(s, t)),
        },
    }
}

fn quiet(says: String, t: &Theme) -> El {
    text(says).key("moving").font(t.font.control).color(t.p.muted)
}

/// The transcript over the dock, in the pane below the header that the dock's caps are shares of.
fn below_header(transcript: El, root: &crate::WindowShell, t: &Theme) -> El {
    let s = root.session();
    let raised = s.transcript_view().scroll.buttons().down;
    chat_body(t).child(transcript).children(chat::dock(root, raised, t))
}

fn chat_body(t: &Theme) -> El {
    let theme = *t;
    col()
        .key("chat-body")
        .w_full()
        .grow(size::FILL)
        .min_h(size::ZERO)
        .clip_rounded(size::ZERO)
        .on_layout_tx(move |s: &mut WindowShell, rect, tx: &mut Tx| s.session_mut().chat_pane_laid(rect, &theme, tx))
}

fn empty(s: &State, t: &Theme) -> El {
    let (title, hint) = if s.sidebar.tab == Tab::Automations {
        ("No automation open", "Pick an automation in the sidebar, or start one with + New.")
    } else if s.rows().is_empty() {
        ("No sessions yet", "Sessions appear here as your coding agents write them.")
    } else {
        ("No session open", "Pick a session in the sidebar (⌘1).")
    };
    col()
        .key("empty-state")
        .w_full()
        .grow(size::FILL)
        .min_h(size::ZERO)
        .center()
        .gap(t.space.sm)
        .child(glyph(&SESSIONS, size::EMPTY_ICON).color(t.p.dim))
        .child(text(title).key("empty-title").font(t.font.name).color(t.p.muted))
        .child(text(hint).key("empty-hint").font(t.font.control).color(t.p.muted))
}
