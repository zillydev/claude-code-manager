//! What names a turn, and which of a session's messages no turn shows.

use std::collections::{HashMap, HashSet};

use super::Turn;
use crate::session::event::Event;
use crate::session::{tree, Session};

/// Give each turn the shortest prefix of its head uuid (from 8 digits) that no other turn's uuids share.
pub(crate) fn assign_ids(turns: &mut [Turn]) {
    let mut by8: HashMap<String, HashSet<usize>> = HashMap::new();
    for (i, t) in turns.iter().enumerate() {
        for u in &t.uuids {
            by8.entry(u.chars().take(8).collect()).or_default().insert(i);
        }
    }
    let ids: Vec<String> = turns
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let Some(head) = t.uuids.first() else { return String::new() };
            let short: String = head.chars().take(8).collect();
            let rivals: Vec<usize> = by8.get(&short).into_iter().flatten().copied().filter(|j| *j != i).collect();
            if rivals.is_empty() {
                return short;
            }
            (9..=head.len())
                .map(|len| &head[..len])
                .find(|p| !rivals.iter().any(|j| turns[*j].uuids.iter().any(|u| u.starts_with(p))))
                .unwrap_or(head)
                .to_string()
        })
        .collect();
    for (t, id) in turns.iter_mut().zip(ids) {
        t.id = id;
    }
}

pub(super) fn abandoned(session: &Session) -> usize {
    let on_path: HashSet<uuid::Uuid> = tree::segments_with_leaf(&session.events, session.leaf)
        .iter()
        .flatten()
        .filter_map(|e| e.uuid())
        .collect();
    session.events.iter().filter(|e| rewound(e, &on_path)).count()
}

/// A message the session rewound away from: one of its own off `on_path`, the lines its trees show. A sidechain's
/// lines are its agent's, and a parallel call's result is a sibling off the path, not a rewound message.
pub fn rewound(ev: &Event, on_path: &HashSet<uuid::Uuid>) -> bool {
    let message = match ev {
        Event::Assistant(a) => !a.is_sidechain,
        Event::User(u) => !u.is_sidechain && !ev.hidden_from_transcript() && !ev.is_tool_results_only(),
        _ => false,
    };
    message && ev.uuid().is_some_and(|u| !on_path.contains(&u))
}
