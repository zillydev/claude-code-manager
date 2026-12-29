//! An OpenCode session's children: every subagent below it, each a session of the same database. One a subagent spawned
//! names it as its parent agent.

use std::path::Path;

use serde_json::Value;

use super::Child;
use crate::session::reader::DocKind;
use crate::store::opencode::{descendants, sessions, Locator};

/// Fills `out` with every subagent below the session at `path`.
pub(super) fn walk(path: &Path, out: &mut Vec<Child>) {
    let Some(session) = Locator::parse(path) else { return };
    for agent in descendants(&session).unwrap_or_default() {
        let mut c = Child::new(agent.session.id.clone(), DocKind::Subagent, agent.session.path());
        c.parent_agent = Some(agent.parent).filter(|parent| *parent != session.id);
        c.tool_use_id = agent.call;
        (c.role, c.description) = (agent.agent, agent.title);
        let meta = [("agentType", &c.role), ("description", &c.description)];
        c.meta = meta.into_iter().filter_map(|(k, v)| Some((k.to_string(), Value::from(v.clone()?)))).collect();
        out.push(c);
    }
}

/// The handle of the session `id` at `path`, as `resolve_session` names it: OpenCode's ids open with the time they were
/// made at, which sessions made together share.
pub(super) fn session_short(path: &Path, id: &str) -> String {
    let others = Locator::parse(path).map(|session| sessions(&session.db)).unwrap_or_default();
    crate::store::paths::short_id(id, others.iter().map(|s| s.id.as_str()))
}
