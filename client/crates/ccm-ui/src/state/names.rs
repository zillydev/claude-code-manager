//! How a row and the header name a session and show what it is doing.

use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::meta::SessionMeta;
use ccm_domain::naming::{UNTITLED, truncate_title};
use ccm_domain::{Provider, SessionId, SessionRow, SessionState};

use crate::tokens::glyphs::Status;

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

/// The shell command that resumes `id` in its CLI, as the Details popover copies it.
pub fn resume_command(provider: Provider, id: &SessionId) -> String {
    match provider {
        Provider::Claude => format!("claude --resume {id}"),
        Provider::Agy => format!("agy --conversation {id}"),
    }
}

/// A row's context size: `2.4k tok`.
pub fn row_tokens_label(n: u64) -> String {
    format!("{} tok", tokens_label(n))
}

/// A token count as the Details popover shows it: `950`, `12.3k`, `1.2M`.
pub fn tokens_label(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{}.{}k", n / 1_000, n % 1_000 / 100),
        _ => format!("{}.{}M", n / 1_000_000, n % 1_000_000 / 100_000),
    }
}
