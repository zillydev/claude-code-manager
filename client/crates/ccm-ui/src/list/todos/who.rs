//! Who holds, finished or noted a todo. Nothing here is a link: a Todos window never leads to a chat.

use ccm_domain::backend::projects::{ProjectsDoc, WorkspaceRecord};
use ccm_domain::backend::todos::{TodoDoneBy, TodoItem};

use crate::state::{Named, state_status};
use crate::tokens::glyphs::Status;

/// A workspace and the session in it, or `you`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Actor {
    pub lead: String,
    pub session: Option<String>,
}

impl Actor {
    pub fn text(&self) -> String {
        match &self.session {
            Some(session) => format!("{} · {session}", self.lead),
            None => self.lead.clone(),
        }
    }
}

fn workspace_name(id: &str, projects: &ProjectsDoc) -> String {
    projects.workspace(id).map_or_else(|| "a removed workspace".to_owned(), WorkspaceRecord::shown_name)
}

/// The app writes for its user with neither a workspace nor a session; an author nobody recorded is not them.
pub fn actor<'a>(by: Option<&TodoDoneBy>, projects: &ProjectsDoc, session: impl Fn(&str) -> Option<&'a Named>) -> Actor {
    let plain = |lead: &str| Actor { lead: lead.to_owned(), session: None };
    let Some(by) = by else { return plain("unknown") };
    let named = by.session.as_deref().map(|id| session(id).map(|n| n.name.clone()));
    match (&by.workspace, named) {
        (Some(id), named) => Actor { lead: workspace_name(id, projects), session: named.flatten() },
        (None, Some(named)) => plain(&named.unwrap_or_else(|| "a session".to_owned())),
        (None, None) => plain("you"),
    }
}

/// A claim as its line reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimSays {
    pub workspace: String,
    pub session: Option<String>,
    /// The session is mid-turn or waits for the user.
    pub status: Option<Status>,
    /// Nobody works under it any more, and why.
    pub ended: Option<&'static str>,
    /// `workspace` names nobody at work, so it draws dim.
    pub quiet: bool,
}

/// `item`'s claim; `listed` once the session list is in, before which a session it lacks is only not known yet.
pub fn claim_says<'a>(
    item: &TodoItem,
    projects: &ProjectsDoc,
    session: impl Fn(&str) -> Option<&'a Named>,
    listed: bool,
) -> Option<ClaimSays> {
    let claim = item.claimed_by.as_ref()?;
    let named = claim.session.as_deref().and_then(session);
    let ended = match () {
        () if item.stale => Some("workspace archived"),
        () if claim.session.is_some() && named.is_none() && listed => Some("session ended"),
        () => None,
    };
    let status = named.and_then(|n| n.state).map(state_status).filter(|s| *s != Status::Idle && ended.is_none());
    Some(ClaimSays {
        workspace: item.claimed_by_name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| workspace_name(&claim.workspace, projects)),
        session: named.map(|n| n.name.clone()).filter(|_| ended.is_none()),
        status,
        ended,
        quiet: ended.is_some(),
    })
}
