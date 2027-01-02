//! Remote times on this Mac's clock, and waking every connection after the Mac slept.
use super::DaemonBackend;
use crate::hosts::Clock;
use ccm_domain::backend::MetaCommand;
use ccm_domain::backend::transcript::{Turn, TurnKind};
use ccm_domain::{MachineId, SessionId, SessionRow, archive};
use std::collections::BTreeMap;
use std::sync::{
    Weak,
    mpsc::{self, RecvTimeoutError},
};
use std::time::{Duration, Instant};

const WAKE_POLL: Duration = Duration::from_secs(2);
const WAKE_JUMP_MS: i64 = 5000;
/// A measured skew under this is the round trip's own noise: ages and find bounds are coarser than it.
const SKEW_FLOOR_MS: i64 = 1000;

/// The skew a measured `server_now - local_now` stands for: none when it is within the measurement's noise, so two
/// synced clocks never reorder identical times or shift a bound by a rounded second.
pub(super) fn skew(measured_ms: i64) -> i64 {
    if measured_ms.abs() < SKEW_FLOOR_MS { 0 } else { measured_ms }
}

/// `offset_ms` is the machine's `server_now - local_now`.
pub(super) fn localize_rows(machine: &MachineId, offset_ms: i64, rows: &mut [SessionRow]) {
    for row in rows {
        row.machine.clone_from(machine);
        row.mtime_ms = row.mtime_ms.saturating_sub(offset_ms);
        row.last_event_ms = row.last_event_ms.map(|ms| ms.saturating_sub(offset_ms));
    }
}

pub(super) fn localize_marks(offset_ms: i64, marks: BTreeMap<SessionId, i64>) -> BTreeMap<SessionId, i64> {
    marks.into_iter().map(|(id, ms)| (id, ms.saturating_sub(offset_ms))).collect()
}

/// A transcript's times, on the clock its session's row and read mark are on.
pub(super) fn localize_turns(offset_ms: i64, turns: &mut [Turn]) {
    if offset_ms == 0 {
        return;
    }
    for turn in turns {
        let blocks = match &mut turn.kind {
            TurnKind::Assistant { block_times, .. } => block_times.as_mut_slice(),
            _ => &mut [],
        };
        for ms in blocks.iter_mut().chain([&mut turn.at_ms]).flatten() {
            *ms = ms.saturating_sub(offset_ms);
        }
    }
}

/// `localize_marks` the other way: a time on this Mac's clock as the machine's own reads it.
pub(super) fn remote_ms(offset_ms: i64, local_ms: i64) -> i64 {
    local_ms.saturating_add(offset_ms)
}

/// The archive marks a meta write carries, on the machine's own clock.
pub(super) fn remote_meta(offset_ms: i64, command: &mut MetaCommand) {
    match command {
        MetaCommand::SetArchived { at_ms: Some(at), .. } => *at = at.saturating_add_signed(offset_ms),
        MetaCommand::Save { base, next } => [base, next].into_iter().for_each(|doc| archive::shift(doc, offset_ms)),
        _ => {}
    }
}

/// `FindOnMachine` bounds are epoch seconds, so the offset rounds to the nearest second.
pub(super) fn remote_secs(offset_ms: i64, local_secs: Option<i64>) -> Option<i64> {
    local_secs.map(|s| s.saturating_add(offset_ms.saturating_add(500).div_euclid(1000)))
}

/// The monotonic clock stands still while the Mac sleeps and the wall clock does not.
pub(super) fn slept(wall_elapsed_ms: i64, mono_elapsed_ms: i64) -> bool {
    wall_elapsed_ms.saturating_sub(mono_elapsed_ms) > WAKE_JUMP_MS
}

/// Ends when `stop`'s sender drops.
pub(super) fn watch_wake(daemons: Vec<Weak<DaemonBackend>>, now: Clock, stop: mpsc::Receiver<()>) -> std::io::Result<()> {
    crate::util::thread("ccm-wake-watch", move || {
        let (mut wall, mut mono) = (now(), Instant::now());
        while let Err(RecvTimeoutError::Timeout) = stop.recv_timeout(WAKE_POLL) {
            let (w, m) = (now(), Instant::now());
            let mono_ms = i64::try_from(m.duration_since(mono).as_millis()).unwrap_or(i64::MAX);
            if slept(w.saturating_sub(wall), mono_ms) {
                for daemon in daemons.iter().filter_map(Weak::upgrade) {
                    daemon.woke(w);
                }
            }
            (wall, mono) = (w, m);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccm_domain::{LineageRefs, Provider, SessionState};

    #[test]
    fn noise_under_a_second_is_no_skew_and_a_real_skew_is_kept() {
        assert_eq!((skew(0), skew(37), skew(-999)), (0, 0, 0));
        assert_eq!((skew(1000), skew(-90_000)), (1000, -90_000));
        assert_eq!(remote_secs(skew(480), Some(60)), Some(60), "a synced machine's bounds stay where the user put them");
    }

    fn row(mtime_ms: i64, last_event_ms: Option<i64>) -> SessionRow {
        SessionRow {
            id: SessionId::new("s").unwrap(),
            machine: MachineId::Local,
            title: String::new(),
            has_generated_title: false,
            project: String::new(),
            state: SessionState::Idle,
            provider: Provider::Claude,
            cwd: None,
            git_branch: None,
            file_path: String::new(),
            mtime_ms,
            last_event_ms,
            latest_prompt: None,
            awaiting_input: false,
            open_asks: Vec::new(),
            total_tokens: 0,
            model: None,
            effort: None,
            spawned_by: None,
            automation: None,
            lineage: LineageRefs::default(),
        }
    }

    #[test]
    fn remote_rows_carry_their_machine_and_this_macs_clock() {
        let remote = MachineId::Remote("m".into());
        let mut rows = [row(10_000, Some(9_000)), row(5_000, None)];
        localize_rows(&remote, 3_000, &mut rows);
        assert!(rows.iter().all(|r| r.machine == remote));
        assert_eq!((rows[0].mtime_ms, rows[0].last_event_ms), (7_000, Some(6_000)));
        assert_eq!((rows[1].mtime_ms, rows[1].last_event_ms), (2_000, None));
        localize_rows(&remote, -1_000, &mut rows[1..]);
        assert_eq!(rows[1].mtime_ms, 3_000, "a remote clock behind ours moves times later");
    }

    #[test]
    fn a_transcripts_every_time_moves_to_this_macs_clock() {
        use ccm_domain::backend::Transcript;
        use ccm_domain::backend::transcript::Block;
        for (offset, moved) in [(3_000, [7_000, 8_000]), (-3_000, [13_000, 14_000])] {
            let kind = TurnKind::Assistant {
                model: None,
                effort: None,
                fast: None,
                blocks: vec![Block::Text { text: "x".into() }; 2],
                context_tokens: None,
                block_times: vec![Some(11_000), None],
            };
            let mut turns = Transcript::fresh(SessionId::new("s").unwrap(), None).turns;
            turns.push(Turn {
                uuid: "u".into(),
                uuids: vec![],
                sent_as: None,
                merged_uuids: vec![],
                message_ids: vec![],
                fork_uuid: None,
                at_ms: Some(10_000),
                kind,
            });
            localize_turns(offset, &mut turns);
            assert_eq!(turns[0].at_ms, Some(moved[0]));
            assert!(matches!(&turns[0].kind, TurnKind::Assistant { block_times, .. } if *block_times == [Some(moved[1]), None]));
        }
    }

    #[test]
    fn read_marks_and_find_bounds_convert_in_opposite_directions() {
        let id = SessionId::new("s").unwrap();
        assert_eq!(localize_marks(2_000, BTreeMap::from([(id.clone(), 10_000)])), BTreeMap::from([(id, 8_000)]));
        assert_eq!(remote_ms(2_000, 8_000), 10_000);
        assert_eq!(remote_secs(2_400, Some(100)), Some(102));
        assert_eq!(remote_secs(2_600, Some(100)), Some(103));
        assert_eq!(remote_secs(-2_600, Some(100)), Some(97));
        assert_eq!(remote_secs(5_000, None), None);
    }

    #[test]
    fn an_archive_mark_goes_out_on_the_machines_clock_and_comes_back_on_this_macs() {
        let id = SessionId::new("s").unwrap();
        let mut archive = MetaCommand::SetArchived { sessions: vec![id.clone()], at_ms: Some(8_000) };
        remote_meta(2_000, &mut archive);
        assert_eq!(archive, MetaCommand::SetArchived { sessions: vec![id.clone()], at_ms: Some(10_000) });
        let mut back = MetaCommand::SetArchived { sessions: vec![id], at_ms: None };
        remote_meta(2_000, &mut back);
        assert!(matches!(back, MetaCommand::SetArchived { at_ms: None, .. }));
        let doc = |at| {
            let mut doc = ccm_domain::backend::MetaDoc::default();
            doc.sessions.entry("s".into()).or_default().archived_at_ms = Some(at);
            doc
        };
        let mut save = MetaCommand::Save { base: doc(8_000), next: doc(8_000) };
        remote_meta(-3_000, &mut save);
        assert_eq!(save, MetaCommand::Save { base: doc(5_000), next: doc(5_000) });
    }

    #[test]
    fn only_a_wall_clock_jump_past_the_monotonic_one_is_a_wake() {
        assert!(!slept(2_000, 2_000));
        assert!(!slept(7_000, 2_000), "five seconds of skew is not a sleep");
        assert!(slept(7_001, 2_000));
        assert!(slept(3_600_000, 2_000));
        assert!(!slept(-60_000, 2_000), "a wall clock set back is not a sleep");
        assert!(!slept(2_000, 30_000), "a stalled wall clock is not a sleep");
    }
}
