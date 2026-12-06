//! The poller's per-session rows: stamped with what only the app knows (which sessions its
//! terminals run, what claude reported there), then read out by the status machine.

use std::collections::{BTreeMap, BTreeSet};

use claude_code_manager_core::session::status::{verdict, ExternalState, FileTurn, Indicator, Terminal};
use claude_code_manager_core::session::summary::SessionSummary;
use claude_code_manager_core::store::paths::{self, Roots};
use claude_code_manager_core::store::Provider;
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
    pub provider: Provider,
}

fn stamp(a: &mut SessionActivity, h: Option<&Hosted>, exited: Option<i64>) {
    a.hosted = h.is_some();
    a.host = h.map(|h| h.kind);
    a.owner = h.map(|h| h.owner.clone());
    a.state.terminal = h.map(|h| Terminal {
        started_at: h.started_at,
        busy_at: h.last_busy_at,
        interrupt_at: h.last_interrupt_at,
    });
    a.state.report = h.and_then(|h| h.program.as_ref()).map(|p| p.report());
    a.state.exited_at = exited;
}

fn epoch_secs(t: std::time::SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The file region as the discovery snapshot last saw it.
fn summary_file(s: &SessionSummary) -> FileTurn {
    FileTurn::from_last(s.last_event_at.map(epoch_secs), s.awaiting_input)
}

/// A row for a session the scan skipped, from the discovery snapshot. The scan reports every Agy
/// session a process holds, so one it skipped is held by none.
fn minted(s: &SessionSummary) -> SessionActivity {
    let mut row = SessionActivity::from_file(s.id.to_string(), summary_file(s));
    if s.provider == Provider::Agy {
        row.state.external = Some(ExternalState::Free);
    }
    row
}

/// Stamp the terminal region on the scanned rows, and mint rows for hosted or just-exited sessions the scan
/// skipped (it reads only files touched in the last 60s). `sessions` is read only when minting.
pub fn stamp_hosted(
    activity: &mut Vec<SessionActivity>,
    hosted: &[Hosted],
    exits: &BTreeMap<String, i64>,
    sessions: impl FnOnce() -> Vec<SessionSummary>,
    roots: &Roots,
) {
    let by_id: BTreeMap<&str, &Hosted> = hosted.iter().map(|h| (h.session_id.as_str(), h)).collect();
    for a in activity.iter_mut() {
        stamp(a, by_id.get(a.id.as_str()).copied(), exits.get(&a.id).copied());
    }
    let mut want: BTreeSet<&str> = by_id.keys().copied().collect();
    want.extend(exits.keys().map(String::as_str));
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
        let mut row = s.map_or_else(|| SessionActivity::from_file(id.to_string(), FileTurn::Empty), minted);
        stamp(&mut row, h, exits.get(id).copied());
        if row.state.file == FileTurn::Empty {
            let Some(h) = h else { continue };
            let Some(file_path) = s.map(|s| s.file_path.clone()).or_else(|| pending_path(h, roots)) else { continue };
            row.last_event_at = h.started_at;
            row.pending = Some(PendingSession {
                cwd: h.cwd.clone(),
                file_path: file_path.to_string_lossy().into_owned(),
                project_label: paths::label_from_cwd(&h.cwd),
                provider: h.provider,
            });
        }
        activity.push(row);
    }
}

/// Where a hosted session discovery has not listed yet will be: Claude Code's file is named by the id it was
/// started under; an `agy` tab still pending has none (empty), one just bound has its database.
fn pending_path(h: &Hosted, roots: &Roots) -> Option<std::path::PathBuf> {
    if crate::terminal::is_pending(&h.session_id) {
        return Some(std::path::PathBuf::new());
    }
    let id = uuid::Uuid::parse_str(&h.session_id).ok()?;
    match h.provider {
        Provider::Claude => Some(paths::session_file_path(roots.claude.as_ref()?, &h.cwd, id)),
        Provider::Agy => Some(paths::agy_conversations_dir(roots.agy.as_ref()?).join(format!("{id}.db"))),
        Provider::Codex => None,
    }
}

/// Sessions whose terminal is stopping: whatever their lock says for the next moments, nothing of ours runs them.
pub fn stamp_closing(activity: &mut [SessionActivity], closing: &std::collections::BTreeSet<String>) {
    for a in activity.iter_mut().filter(|a| closing.contains(&a.id)) {
        if a.state.external.is_some() {
            a.state.external = Some(ExternalState::Free);
        }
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
        let row = read_out(minted(s));
        if row.status.indicator != Indicator::Idle {
            out.push(row);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, UNIX_EPOCH};

    fn roots() -> Roots {
        Roots { claude: Some("/root".into()), ..Roots::default() }
    }

    const NOW: i64 = 1_000_000;
    const ID: &str = "11111111-1111-4111-8111-111111111111";

    fn hosted(id: &str) -> Hosted {
        Hosted {
            session_id: id.into(),
            provider: Provider::Claude,
            owner: "main".into(),
            kind: crate::chat::HostKind::Terminal,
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
            latest_prompt: None,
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
            provider: Provider::Claude,
        }
    }

    fn run(hosted: &[Hosted], sessions: Vec<SessionSummary>) -> Vec<SessionActivity> {
        let mut activity = Vec::new();
        stamp_hosted(&mut activity, hosted, &BTreeMap::new(), || sessions, &roots());
        derive(&activity, &[], &BTreeMap::new(), NOW)
    }

    #[test]
    fn a_hosted_session_with_no_file_gets_a_pending_row() {
        let rows = run(&[hosted(ID)], vec![]);
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert!(r.hosted);
        assert_eq!(r.host, Some(crate::chat::HostKind::Terminal));
        assert_eq!(r.owner.as_deref(), Some("main"));
        assert_eq!(r.last_event_at, NOW - 5, "dated from the spawn");
        let expected = paths::session_file_path(Path::new("/root"), "/work/mono", uuid::Uuid::parse_str(ID).unwrap());
        assert_eq!(
            r.pending,
            Some(PendingSession {
                cwd: "/work/mono".into(),
                file_path: expected.to_string_lossy().into_owned(),
                project_label: "mono".into(),
                provider: Provider::Claude,
            })
        );
    }

    #[test]
    fn a_pending_session_reads_as_waiting_through_its_startup_paint() {
        // last_busy_at NOW-1: the boot banner stamped the terminal busy.
        let r = &run(&[hosted(ID)], vec![])[0];
        assert_ne!(r.status.indicator, Indicator::Running);
        assert!(r.status.awaiting_input);
    }

    #[test]
    fn a_discovered_session_with_no_turns_is_pending_at_its_own_path() {
        let rows = run(&[hosted(ID)], vec![summary(ID, None)]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].pending.as_ref().unwrap().file_path, format!("/found/{ID}.jsonl"));
    }

    #[test]
    fn a_discovered_session_with_turns_is_minted_without_pending() {
        let rows = run(&[hosted(ID)], vec![summary(ID, Some(NOW - 100))]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].last_event_at, NOW - 100);
        assert_eq!(rows[0].state.terminal.unwrap().busy_at, NOW - 1, "a real session keeps its terminal's busy stamp");
        assert_eq!(rows[0].pending, None);
    }

    #[test]
    fn scanned_rows_are_stamped_not_duplicated() {
        let mut activity = vec![SessionActivity::from_file(ID.into(), FileTurn::Claude { at: NOW - 3 })];
        stamp_hosted(&mut activity, &[hosted(ID)], &BTreeMap::new(), || panic!("no row to mint"), &roots());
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
        stamp_hosted(&mut activity, &[], &exits, || vec![quiet], &roots());
        let rows = derive(&activity, &[], &BTreeMap::new(), NOW);
        assert_eq!(rows.len(), 2, "the scan skipped the second; it is minted");
        assert!(rows.iter().all(|r| r.status.indicator == Indicator::Idle && !r.hosted && r.host.is_none()));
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
    fn an_agy_session_the_scan_skipped_is_held_by_no_process() {
        // Its last step was a prompt 90 s ago: a Claude Code session that fresh would count as running.
        let mut crashed = summary(ID, Some(NOW - 90));
        crashed.provider = Provider::Agy;
        assert!(derive(&[], &[crashed.clone()], &BTreeMap::new(), NOW).is_empty(), "idle, so it gets no row");
        crashed.provider = Provider::Claude;
        assert_eq!(derive(&[], &[crashed], &BTreeMap::new(), NOW)[0].status.indicator, Indicator::Running);

        // Finished and unseen, it is unread like any other session.
        let mut done = summary(ID, Some(NOW - 90));
        (done.provider, done.awaiting_input) = (Provider::Agy, true);
        let rows = derive(&[], &[done], &BTreeMap::from([(ID.to_string(), NOW - 500)]), NOW);
        assert_eq!(rows[0].status.indicator, Indicator::Unread);
    }

    #[test]
    fn a_pending_session_needs_a_claude_root_to_name_its_file() {
        let mut activity = Vec::new();
        let agy_only = Roots { agy: Some("/agy".into()), ..Roots::default() };
        stamp_hosted(&mut activity, &[hosted(ID)], &BTreeMap::new(), Vec::new, &agy_only);
        assert!(activity.is_empty());
    }

    #[test]
    fn an_agy_tab_still_pending_gets_a_row_with_no_file() {
        let mut h = hosted("pending:abc");
        h.provider = Provider::Agy;
        let rows = run(&[h], vec![]);
        let p = rows[0].pending.as_ref().expect("a pending row");
        assert_eq!((p.file_path.as_str(), p.provider), ("", Provider::Agy));
    }

    #[test]
    fn an_agy_tab_just_bound_is_pending_at_its_database() {
        let mut h = hosted(ID);
        h.provider = Provider::Agy;
        let mut activity = Vec::new();
        let both = Roots { claude: Some("/root".into()), agy: Some("/agy".into()), codex: None };
        stamp_hosted(&mut activity, &[h], &BTreeMap::new(), Vec::new, &both);
        assert_eq!(activity[0].pending.as_ref().unwrap().file_path, format!("/agy/conversations/{ID}.db"));
    }

    #[test]
    fn a_closing_agy_session_is_held_by_no_process() {
        let mut row = SessionActivity::from_file(ID.into(), FileTurn::Claude { at: NOW - 1 });
        row.state.external = Some(ExternalState::Running);
        let claude = SessionActivity::from_file("c".into(), FileTurn::Claude { at: NOW - 1 });
        let mut rows = [row, claude];
        stamp_closing(&mut rows, &[ID.to_string(), "c".to_string()].into());
        assert_eq!(rows[0].state.external, Some(ExternalState::Free), "its lock outlives the close by a moment");
        assert_eq!(rows[1].state.external, None, "Claude Code has no lock to read");
    }

    #[test]
    fn a_view_reaches_every_row() {
        let mut activity = vec![SessionActivity::from_file(ID.into(), FileTurn::User { at: NOW - 3 })];
        stamp_hosted(&mut activity, &[], &BTreeMap::new(), Vec::new, &roots());
        assert_eq!(derive(&activity, &[], &BTreeMap::from([(ID.to_string(), NOW - 9)]), NOW)[0].status.indicator, Indicator::Unread);
        assert_eq!(derive(&activity, &[], &BTreeMap::from([(ID.to_string(), NOW - 3)]), NOW)[0].status.indicator, Indicator::Idle);
    }
}
