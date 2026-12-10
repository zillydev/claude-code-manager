//! How a row and the header name a session and show what it is doing.

use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::meta::SessionMeta;
use ccm_domain::naming::{UNTITLED, truncate_title};
use ccm_domain::{Provider, SessionId, SessionRow, SessionState};

use super::catalog::{Data, Retitle};
use crate::tokens::glyphs::Status;

/// What a row and the header show in place of the `› prompt` while a regenerated title is out (the name muted too) or
/// failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitleStatus {
    pub says: String,
    pub failed: bool,
}

pub fn title_status(data: &Data, session: &SessionId) -> Option<TitleStatus> {
    Some(match data.retitle(session)? {
        Retitle::Asking { quiet: true, .. } => return None,
        Retitle::Asking { quiet: false, .. } => TitleStatus { says: "Regenerating title…".to_owned(), failed: false },
        Retitle::Failed(why) => TitleStatus { says: format!("Couldn't regenerate: {why}"), failed: true },
    })
}

/// The name a session goes by, its alias first, then its CLI's title, then its latest prompt; and the latest prompt
/// to show beneath it when that says something the name does not.
pub fn display_name(row: &SessionRow, meta: Option<&SessionMeta>) -> (String, Option<String>) {
    let alias = meta.and_then(|m| m.alias.as_deref()).map(str::trim).filter(|a| !a.is_empty()).map(truncate_title);
    let prompt = row.latest_prompt.as_deref().map(truncate_title).filter(|p| !p.is_empty());
    let titled = Some(row.title.clone()).filter(|t| !t.is_empty() && t != UNTITLED);
    let name = alias.or(titled).or_else(|| prompt.clone()).unwrap_or_else(|| UNTITLED.to_owned());
    let beneath = prompt.filter(|p| *p != name);
    (name, beneath)
}

/// A row's dot: its live host's state when one runs, else the row's; an idle session is `unread` (`list::unread`).
pub fn status(row: &SessionRow, host: Option<&SessionActivity>, unread: bool) -> Status {
    match host.map_or(row.state, |h| h.state) {
        SessionState::Idle if unread => Status::Unread,
        state => state_status(state),
    }
}

/// The dot for a session in `state`, for a host the list does not show.
pub fn state_status(state: SessionState) -> Status {
    match state {
        SessionState::Running => Status::Running,
        SessionState::AwaitingInput => Status::Waiting,
        SessionState::Idle => Status::Idle,
    }
}

/// The shell command that resumes `id` in its CLI, as the fork banner shows and copies it.
pub fn resume_command(provider: Provider, id: &SessionId) -> String {
    match provider {
        Provider::Claude => format!("claude --resume {id}"),
        Provider::Agy => format!("agy --conversation {id}"),
        Provider::Codex => format!("codex resume {id}"),
    }
}

/// A row's context size: `2k tok`.
pub fn row_tokens_label(n: u64) -> String {
    format!("{} tok", ccm_domain::details::compact_tokens(n))
}
