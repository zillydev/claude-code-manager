//! How a row and the header name a session and show what it is doing.

use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::automations::RunStatus;
use ccm_domain::backend::meta::SessionMeta;
use ccm_domain::naming::{UNTITLED, truncate_title};
use ccm_domain::{SessionId, SessionRow, SessionState};

use super::catalog::{Data, Retitle};
use crate::chat::model::{DEFAULT_ID, Shown, model_title};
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
        Retitle::Asking { .. } => TitleStatus { says: "Regenerating title…".to_owned(), failed: false },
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

/// What a row's session is doing: its live host's state when one runs, else the row's; an idle session is `unread`
/// (`list::unread`).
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
        SessionState::Background => Status::Background,
        SessionState::AwaitingInput => Status::Waiting,
        SessionState::Idle => Status::Idle,
    }
}

/// The dot of a run, as a session doing the same has it.
pub fn run_status(status: RunStatus) -> Status {
    match status {
        RunStatus::Waiting => Status::Waiting,
        RunStatus::Running | RunStatus::Settling | RunStatus::Canceling | RunStatus::Pending => Status::Running,
        RunStatus::Retrying => Status::Background,
        _ => Status::Idle,
    }
}

/// A row's model and effort as the composer's chip words them (`Opus 5.5 · high`): its live host's settings once that
/// names a model, else what its file says the last reply ran on; `None` when neither names one.
pub fn row_model_label(data: &Data, row: &SessionRow) -> Option<String> {
    let chat = data.chat_of(&row.id).filter(|c| c.hosted());
    let info = chat.and_then(|c| c.info.as_ref()).or_else(|| data.info_on(&row.machine, row.provider));
    let models = info.map(|i| i.models.as_slice()).unwrap_or_default();
    let named = |m: &Option<String>| m.as_deref().is_some_and(|m| !m.is_empty() && m != DEFAULT_ID);
    let shown = match chat.map(|c| &c.settings).filter(|a| named(&a.model)) {
        Some(live) => Shown { model: live.model.clone(), effort: live.effort.clone(), ..Shown::default() }
            .normalized(row.provider, models)
            .with_model_defaults(row.provider, models),
        None => Shown { model: row.model.clone(), effort: row.effort.clone(), ..Shown::default() }.normalized(row.provider, models),
    };
    let name = model_title(models, shown.model.as_deref().filter(|m| !m.is_empty())?);
    Some(match shown.said_level() {
        Some(level) => format!("{name} · {level}"),
        None => name,
    })
}

/// `row_model_label`'s model alone, where a line has no room for its effort.
pub fn row_model_name(data: &Data, row: &SessionRow) -> Option<String> {
    let label = row_model_label(data, row)?;
    Some(label.split_once(" · ").map_or(label.as_str(), |(name, _)| name).to_owned())
}

/// A row's context size: `2k tok`.
pub fn row_tokens_label(n: u64) -> String {
    format!("{} tok", ccm_domain::details::compact_tokens(n))
}

#[cfg(test)]
mod tests;
