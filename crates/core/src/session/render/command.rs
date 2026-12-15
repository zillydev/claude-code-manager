//! A local slash command's turn: the line that runs it and the output line under it.

use std::collections::HashSet;

use uuid::Uuid;

use super::{push_turn, RenderedTurn};
use crate::session::event::Event;
use crate::session::local_command;

/// What `ev` printed, when it is a local command's output line.
pub(super) fn printed(ev: &Event) -> Option<String> {
    match ev {
        Event::User(u) if !u.is_meta.unwrap_or(false) => local_command::output(&u.message.content.text()).map(str::to_string),
        Event::System(s) if s.subtype.as_deref() == Some("local_command") => local_command::output(&s.content).map(str::to_string),
        _ => None,
    }
}

/// A `<local-command-stdout>` line: its command's output when the turn before is that command, kept for the join when
/// its command line is off this path (a tail batch starting with it), otherwise drawn nowhere.
pub(super) fn push_output(turns: &mut Vec<RenderedTurn>, ev: &Event, text: String, on_path: &HashSet<Uuid>) {
    let Some(parent) = ev.parent_uuid() else { return };
    let under = matches!(turns.last(), Some(RenderedTurn::Command { uuids, output: None, .. }) if uuids.first() == Some(&parent.to_string()));
    if !under && on_path.contains(&parent) {
        return;
    }
    let uuids = ev.uuid().map(|u| u.to_string()).into_iter().collect();
    push_turn(turns, RenderedTurn::CommandOutput { timestamp: ev.timestamp(), parent: parent.to_string(), text, uuids });
}

pub(super) fn command_turn(ev: &Event, command: String) -> RenderedTurn {
    RenderedTurn::Command { timestamp: ev.timestamp(), command, uuids: ev.uuid().map(|u| u.to_string()).into_iter().collect(), output: None }
}

/// A TUI forked skill's `/name args` user line has no echo around it; the output line under it (`next`) marks it a command.
pub(super) fn bare_command(ev: &Event, text: &str, next: Option<&&Event>) -> Option<String> {
    let answered = next.is_some_and(|n| n.parent_uuid() == ev.uuid() && printed(n).is_some());
    (answered && text.trim_start().starts_with('/')).then(|| text.trim().to_string())
}
