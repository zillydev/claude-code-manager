//! Archived sessions: the user's mark in `session-meta.json`, held against the session's last turn so that any newer one
//! brings the session back.

use std::collections::BTreeSet;

use crate::backend::MetaDoc;
use crate::backend::meta::SessionMeta;
use crate::workers::{Owner, WorkerGraph};
use crate::{SessionId, SessionRow, SessionState};

/// Why a working session is not archived.
pub const WORKING: &str = "it is still working or waiting for you";

/// `Event::Failed`'s `what` for an archive refused after it was asked.
pub const FAILURE: &str = "archive";

/// Why nothing is archived on `machine`, whose `ccm` does not offer `wire::ARCHIVE`.
pub fn older(machine: &str) -> String {
    format!("{machine} runs an older ccm that cannot archive: update it first")
}

/// Whether the user archived `row`'s session and it has taken no turn since. A row with no turn has none to compare: its
/// file's time moves with a rename. A session at work is never hidden, which its caller checks.
pub fn archived(meta: Option<&SessionMeta>, row: &SessionRow) -> bool {
    let Some(at) = meta.and_then(|m| m.archived_at_ms) else { return false };
    row.last_event_ms.is_none_or(|turn| epoch(turn) <= at)
}

/// Every archived session of `rows`, and the workers that hide with one.
pub fn hidden(rows: &[SessionRow], meta: &MetaDoc) -> BTreeSet<SessionId> {
    let graph = WorkerGraph::new(rows, meta);
    let away = rows.iter().filter(|r| !graph.is_attached(&r.id) && archived(meta.sessions.get(r.id.as_str()), r));
    away.flat_map(|r| graph.descendants(&Owner::Session(r.id.clone())).into_iter().chain([r.id.clone()])).collect()
}

/// The mark that archives a session now, from its row and those of the workers that hide with it: no turn they already hold
/// is newer, even one dated by a clock ahead of this one.
pub fn stamp<'a>(now_ms: i64, rows: impl IntoIterator<Item = &'a SessionRow>) -> u64 {
    rows.into_iter().filter_map(|r| r.last_event_ms).fold(epoch(now_ms), |at, turn| at.max(epoch(turn)))
}

/// Whether `row`'s own session keeps it from being archived: it works, or asks the user something.
pub fn holds(meta: Option<&SessionMeta>, row: &SessionRow) -> bool {
    row.state != SessionState::Idle || SessionMeta::open_asks(meta, row).next().is_some()
}

/// Moves every mark in `doc` by `offset_ms`, from one machine's clock to another's.
pub fn shift(doc: &mut MetaDoc, offset_ms: i64) {
    for at in doc.sessions.values_mut().filter_map(|m| m.archived_at_ms.as_mut()) {
        *at = at.saturating_add_signed(offset_ms);
    }
}

fn epoch(ms: i64) -> u64 {
    u64::try_from(ms).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::appearance::testkit::row;

    fn turned(last_event_ms: Option<i64>) -> SessionRow {
        SessionRow { last_event_ms, ..row("s", Default::default()) }
    }

    fn marked(at: u64) -> SessionMeta {
        SessionMeta { archived_at_ms: Some(at), ..SessionMeta::default() }
    }

    #[test]
    fn only_a_strictly_newer_turn_brings_a_session_back() {
        let at = |turn| archived(Some(&marked(100)), &turned(turn));
        assert!(at(Some(99)) && at(Some(100)) && !at(Some(101)));
        assert!(at(None), "no turn is newer, whatever the file's own time says");
        assert!(!archived(None, &turned(Some(1))) && !archived(Some(&SessionMeta::default()), &turned(None)));
    }

    #[test]
    fn a_rename_that_only_touches_the_file_brings_nothing_back() {
        let renamed = SessionRow { mtime_ms: 9_000, ..turned(None) };
        assert!(archived(Some(&marked(100)), &renamed));
    }

    #[test]
    fn a_question_left_open_holds_a_session_until_it_is_closed() {
        let asking = SessionRow { open_asks: vec!["q".into()], ..turned(Some(1)) };
        assert!(holds(None, &asking));
        assert!(!holds(Some(&SessionMeta { closed_asks: vec!["q".into()], ..SessionMeta::default() }), &asking));
        for state in [SessionState::Running, SessionState::Background, SessionState::AwaitingInput] {
            assert!(holds(None, &SessionRow { state, ..turned(None) }));
        }
    }

    proptest! {
        #[test]
        fn a_sessions_own_stamp_archives_it_and_is_the_later_of_now_and_the_newest_turn_under_it(
            now in 0i64..1_000,
            turns in prop::collection::vec(prop::option::of(0i64..2_000), 1..6),
        ) {
            // The first is the session, the rest the workers that hide with it.
            let rows: Vec<SessionRow> = turns.iter().copied().map(turned).collect();
            let alone = stamp(now, &rows[..1]);
            prop_assert_eq!(alone, turns[0].unwrap_or(0).max(now).unsigned_abs());
            prop_assert!(archived(Some(&marked(alone)), &rows[0]));
            let group = stamp(now, &rows);
            prop_assert_eq!(group, turns.iter().flatten().copied().fold(now, i64::max).unsigned_abs());
            for row in &rows {
                prop_assert!(archived(Some(&marked(group)), row));
            }
        }

        #[test]
        fn a_mark_moved_to_another_clock_and_back_is_the_same(at in 1_000_000u64..2_000_000, offset in -900_000i64..900_000) {
            let mut doc = MetaDoc::default();
            doc.sessions.insert("s".into(), marked(at));
            shift(&mut doc, offset);
            shift(&mut doc, -offset);
            prop_assert_eq!(doc.sessions["s"].archived_at_ms, Some(at));
        }
    }
}
