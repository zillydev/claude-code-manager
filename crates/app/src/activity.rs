//! The poller's per-session rows: stamped with what only the app knows (which sessions its
//! terminals run, what claude's hooks last said), then read out by the status machine.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use claude_code_manager_core::session::status::{verdict, FileTurn, Hook, HookPhase, Indicator, Terminal};
use claude_code_manager_core::session::summary::SessionSummary;
use claude_code_manager_core::store::paths;
use serde::Serialize;

use crate::commands::SessionActivity;
use crate::terminal::Hosted;

/// A session running in a terminal that discovery can't list yet: claude writes
/// its file on the first message, so the row is built from the terminal instead.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PendingSession {
    pub cwd: String,
    pub file_path: String,
    pub project_label: String,
}

fn stamp(a: &mut SessionActivity, h: Option<&Hosted>, hook: Option<&Hook>, exited: Option<i64>) {
    a.hosted = h.is_some();
    a.owner = h.map(|h| h.owner.clone());
    a.state.terminal = h.map(|h| Terminal {
        started_at: h.started_at,
        busy_at: h.last_busy_at,
        interrupt_at: h.last_interrupt_at,
    });
    a.state.report = h.and_then(|h| h.program.as_ref()).map(|p| p.report());
    a.state.hook = hook.copied();
    a.state.exited_at = exited;
}

fn epoch_secs(t: std::time::SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The file region as the discovery snapshot last saw it.
fn summary_file(s: &SessionSummary) -> FileTurn {
    FileTurn::from_last(s.last_event_at.map(epoch_secs), s.awaiting_input)
}

/// Stamp the terminal and hook regions on the scanned rows, and mint rows for hosted, hooked or just-exited
/// sessions the scan skipped (it reads only files touched in the last 60s). `sessions` is read only when minting.
pub fn stamp_hosted(
    activity: &mut Vec<SessionActivity>,
    hosted: &[Hosted],
    exits: &BTreeMap<String, i64>,
    hook_state: &HashMap<String, Hook>,
    sessions: impl FnOnce() -> Vec<SessionSummary>,
    root: &Path,
) {
    let by_id: BTreeMap<&str, &Hosted> = hosted.iter().map(|h| (h.session_id.as_str(), h)).collect();
    for a in activity.iter_mut() {
        stamp(a, by_id.get(a.id.as_str()).copied(), hook_state.get(&a.id), exits.get(&a.id).copied());
    }
    // Awaiting needs no minted row — the discovery snapshot already says so;
    // attention/running have no other carrier.
    let mut want: BTreeSet<&str> = by_id.keys().copied().collect();
    want.extend(exits.keys().map(String::as_str));
    want.extend(hook_state.iter().filter(|(_, h)| h.phase != HookPhase::Awaiting).map(|(id, _)| id.as_str()));
    for a in activity.iter() {
        want.remove(a.id.as_str());
    }
    if want.is_empty() {
        return;
    }
    let sessions = sessions();
    for id in want {
        let s = sessions.iter().find(|s| s.id.to_string() == id);
        let h = by_id.get(id).copied();
        let file = s.map_or(FileTurn::Empty, summary_file);
        let mut row = SessionActivity::from_file(id.to_string(), file);
        stamp(&mut row, h, hook_state.get(id), exits.get(id).copied());
        if file == FileTurn::Empty {
            let Some(h) = h else { continue };
            let file_path = match s {
                Some(s) => s.file_path.clone(),
                None => match uuid::Uuid::parse_str(id) {
                    Ok(u) => paths::session_file_path(root, &h.cwd, u),
                    Err(_) => continue,
                },
            };
            row.last_event_at = h.started_at;
            row.pending = Some(PendingSession {
                cwd: h.cwd.clone(),
                file_path: file_path.to_string_lossy().into_owned(),
                project_label: paths::label_from_cwd(&h.cwd),
            });
        }
        activity.push(row);
    }
}

/// Each row's verdict at `now`, plus a row for every other session whose verdict is not
/// idle, so a session without a row is idle to every consumer.
pub fn derive(
    rows: &[SessionActivity],
    sessions: &[SessionSummary],
    last_viewed: &BTreeMap<String, i64>,
    now: i64,
) -> Vec<SessionActivity> {
    let read_out = |mut a: SessionActivity| {
        a.state.viewed = last_viewed.get(&a.id).copied();
        a.status = verdict(&a.state, now);
        a
    };
    let have: BTreeSet<&str> = rows.iter().map(|a| a.id.as_str()).collect();
    let mut out: Vec<SessionActivity> = rows.iter().cloned().map(read_out).collect();
    for s in sessions {
        let id = s.id.to_string();
        if have.contains(id.as_str()) || s.last_event_at.is_none() {
            continue;
        }
        let row = read_out(SessionActivity::from_file(id, summary_file(s)));
        if row.status.indicator != Indicator::Idle {
            out.push(row);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{Duration, UNIX_EPOCH};

    const NOW: i64 = 1_000_000;
    const ID: &str = "11111111-1111-4111-8111-111111111111";

    fn hosted(id: &str) -> Hosted {
        Hosted {
            session_id: id.into(),
            owner: "main".into(),
            last_busy_at: NOW - 1,
            last_interrupt_at: 0,
            program: None,
            cwd: "/work/mono".into(),
            started_at: NOW - 5,
        }
    }

    fn summary(id: &str, last: Option<i64>) -> SessionSummary {
        SessionSummary {
            id: uuid::Uuid::parse_str(id).unwrap(),
            file_path: PathBuf::from(format!("/found/{id}.jsonl")),
            project_label: "mono".into(),
            cwd: Some("/work/mono".into()),
            git_branch: None,
            title: "t".into(),
            mtime: UNIX_EPOCH,
            last_event_at: last.map(|t| UNIX_EPOCH + Duration::from_secs(t as u64)),
            awaiting_input: false,
            total_tokens: 0,
            forked_from: None,
            copied_from: None,
            copied_overlap: None,
            forked_from_message: None,
            copied_from_message: None,
            fork_boundary: None,
            fork_label: None,
        }
    }

    fn run(hosted: &[Hosted], hooks: &HashMap<String, Hook>, sessions: Vec<SessionSummary>) -> Vec<SessionActivity> {
        let mut activity = Vec::new();
        stamp_hosted(&mut activity, hosted, &BTreeMap::new(), hooks, || sessions, Path::new("/root"));
        derive(&activity, &[], &BTreeMap::new(), NOW)
    }

    #[test]
    fn a_hosted_session_with_no_file_gets_a_pending_row() {
        let rows = run(&[hosted(ID)], &HashMap::new(), vec![]);
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert!(r.hosted);
        assert_eq!(r.owner.as_deref(), Some("main"));
        assert_eq!(r.last_event_at, NOW - 5, "dated from the spawn");
        let expected = paths::session_file_path(Path::new("/root"), "/work/mono", uuid::Uuid::parse_str(ID).unwrap());
        assert_eq!(
            r.pending,
            Some(PendingSession {
                cwd: "/work/mono".into(),
                file_path: expected.to_string_lossy().into_owned(),
                project_label: "mono".into(),
            })
        );
    }

    #[test]
    fn a_pending_session_reads_as_waiting_through_its_startup_paint() {
        // last_busy_at NOW-1: the boot banner stamped the terminal busy.
        let r = &run(&[hosted(ID)], &HashMap::new(), vec![])[0];
        assert_ne!(r.status.indicator, Indicator::Running);
        assert!(r.status.awaiting_input);
    }

    #[test]
    fn a_pending_row_carries_hook_state() {
        let hooks = HashMap::from([(ID.to_string(), Hook { phase: HookPhase::Attention, since: NOW - 2, last: NOW - 2 })]);
        let r = &run(&[hosted(ID)], &hooks, vec![])[0];
        assert_eq!(r.state.hook, Some(Hook { phase: HookPhase::Attention, since: NOW - 2, last: NOW - 2 }));
        assert!(r.pending.is_some());
    }

    #[test]
    fn a_discovered_session_with_no_turns_is_pending_at_its_own_path() {
        let rows = run(&[hosted(ID)], &HashMap::new(), vec![summary(ID, None)]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].pending.as_ref().unwrap().file_path, format!("/found/{ID}.jsonl"));
    }

    #[test]
    fn a_discovered_session_with_turns_is_minted_without_pending() {
        let rows = run(&[hosted(ID)], &HashMap::new(), vec![summary(ID, Some(NOW - 100))]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].last_event_at, NOW - 100);
        assert_eq!(rows[0].state.terminal.unwrap().busy_at, NOW - 1, "a real session keeps its terminal's busy stamp");
        assert_eq!(rows[0].pending, None);
    }

    #[test]
    fn an_unhosted_session_with_no_file_is_never_minted() {
        let hooks = HashMap::from([(ID.to_string(), Hook { phase: HookPhase::Running, since: NOW, last: NOW })]);
        assert!(run(&[], &hooks, vec![]).is_empty());
    }

    #[test]
    fn scanned_rows_are_stamped_not_duplicated() {
        let mut activity = vec![SessionActivity::from_file(ID.into(), FileTurn::Claude { at: NOW - 3 })];
        stamp_hosted(&mut activity, &[hosted(ID)], &BTreeMap::new(), &HashMap::new(), || panic!("no row to mint"), Path::new("/root"));
        let rows = derive(&activity, &[], &BTreeMap::new(), NOW);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].hosted);
        assert_eq!(rows[0].status.indicator, Indicator::Running);
        assert_eq!(rows[0].pending, None);
    }

    #[test]
    fn a_session_whose_terminal_just_exited_is_not_running() {
        // Closed mid-turn 5 s ago: its last line is fresh enough for the backstop to call it running.
        let mut activity = vec![SessionActivity::from_file(ID.into(), FileTurn::Claude { at: NOW - 6 })];
        let exits = BTreeMap::from([(ID.to_string(), NOW - 5), ("44444444-4444-4444-8444-444444444444".to_string(), NOW - 5)]);
        let quiet = summary("44444444-4444-4444-8444-444444444444", Some(NOW - 30));
        stamp_hosted(&mut activity, &[], &exits, &HashMap::new(), || vec![quiet], Path::new("/root"));
        let rows = derive(&activity, &[], &BTreeMap::new(), NOW);
        assert_eq!(rows.len(), 2, "the scan skipped the second; it is minted");
        assert!(rows.iter().all(|r| r.status.indicator == Indicator::Idle && !r.hosted));
    }

    #[test]
    fn every_session_that_is_not_idle_gets_a_row() {
        // Quiet for minutes, so the scan skipped it: finished and unseen, its only carrier is this row.
        let mut unseen = summary(ID, Some(NOW - 488));
        unseen.awaiting_input = true;
        let seen = summary("22222222-2222-4222-8222-222222222222", Some(NOW - 600));
        let fresh = summary("33333333-3333-4333-8333-333333333333", Some(NOW - 100));
        let viewed = BTreeMap::from([(ID.to_string(), NOW - 929), (seen.id.to_string(), NOW)]);
        let rows = derive(&[], &[unseen, seen, fresh.clone()], &viewed, NOW);
        let got: Vec<(String, Indicator, i64)> =
            rows.iter().map(|r| (r.id.clone(), r.status.indicator, r.status.seen_at)).collect();
        assert_eq!(
            got,
            vec![
                (ID.to_string(), Indicator::Unread, NOW - 488),
                (fresh.id.to_string(), Indicator::Running, NOW - 100),
            ]
        );
    }

    #[test]
    fn a_view_reaches_every_row() {
        let mut activity = vec![SessionActivity::from_file(ID.into(), FileTurn::User { at: NOW - 3 })];
        stamp_hosted(&mut activity, &[], &BTreeMap::new(), &HashMap::new(), Vec::new, Path::new("/root"));
        assert_eq!(derive(&activity, &[], &BTreeMap::from([(ID.to_string(), NOW - 9)]), NOW)[0].status.indicator, Indicator::Unread);
        assert_eq!(derive(&activity, &[], &BTreeMap::from([(ID.to_string(), NOW - 3)]), NOW)[0].status.indicator, Indicator::Idle);
    }
}
