//! The status file: who is included (running, unread, hosted; never-viewed is never unread; a hosted session not yet
//! discovered still shows; a session no host here runs as core's verdict reads its file and any outside process), writes
//! only when what consumers see changed, and removal only of what this process wrote.

use std::collections::{BTreeMap, BTreeSet};

use ccm_core::persist::{Holder, HostedSession, Outside, Probed, Published, StatusInputs, StatusPublisher, status_doc};
use ccm_domain::backend::MetaDoc;
use ccm_domain::backend::status::{Indicator, StatusDoc};
use ccm_domain::session::{LineageRefs, Provider, SessionId, SessionRow, SessionState};
use ccm_domain::workers::WorkerGraph;

use super::{names_in, read, temp, write};
use crate::sid;

const NOW_MS: i64 = 1_800_000_000_000;

fn row(id: &str, last_event_ms: Option<i64>, awaiting_input: bool) -> SessionRow {
    SessionRow {
        id: sid(id),
        machine: Default::default(),
        title: format!("title {id}"),
        has_generated_title: false,
        project: "proj".to_owned(),
        state: SessionState::Idle,
        provider: Provider::Claude,
        cwd: Some("/work".to_owned()),
        git_branch: None,
        file_path: format!("/tmp/{id}.jsonl"),
        mtime_ms: last_event_ms.unwrap_or(0),
        last_event_ms,
        latest_prompt: None,
        awaiting_input,
        open_asks: Vec::new(),
        total_tokens: 0,
        model: None,
        effort: None,
        spawned_by: None,
        automation: None,
        lineage: LineageRefs::default(),
    }
}

fn host(id: &str, state: SessionState, window_number: Option<i64>) -> HostedSession {
    HostedSession {
        session: sid(id),
        provider: Provider::Agy,
        cwd: Some("/host".to_owned()),
        state,
        window_number,
        started_ms: NOW_MS - 5_000,
    }
}

static NO_WORKERS: std::sync::LazyLock<WorkerGraph> = std::sync::LazyLock::new(WorkerGraph::default);
static NO_ASKS: BTreeSet<SessionId> = BTreeSet::new();
static NOTHING_OUTSIDE: std::sync::LazyLock<Outside> = std::sync::LazyLock::new(Outside::default);
static NO_WINDOWS: std::sync::LazyLock<BTreeMap<SessionId, i64>> = std::sync::LazyLock::new(BTreeMap::new);

fn inputs<'a>(rows: &'a [SessionRow], hosted: &'a [HostedSession], viewed: &'a BTreeMap<SessionId, i64>) -> StatusInputs<'a> {
    StatusInputs {
        publish: true,
        rows,
        workers: &NO_WORKERS,
        asking: &NO_ASKS,
        archived: &NO_ASKS,
        hosted,
        outside: &NOTHING_OUTSIDE,
        windows: &NO_WINDOWS,
        last_viewed: viewed,
        now_ms: NOW_MS,
    }
}

fn states(doc: &StatusDoc) -> Vec<(&str, Indicator, bool)> {
    doc.sessions.iter().map(|(id, s)| (id.as_str(), s.state, s.hosted)).collect()
}

#[test]
fn only_running_unread_and_hosted_sessions_are_published() {
    let t = NOW_MS - 60_000;
    let rows = [
        row("idle-seen", Some(t), true),
        row("never-viewed", Some(t), true),
        row("unread", Some(t), true),
        row("hosted-running", Some(t), false),
        row("hosted-background", Some(t), true),
        row("hosted-background-unread", Some(t), true),
        row("hosted-background-midturn", Some(t), false),
        row("hosted-idle", Some(t), true),
        row("hosted-asking", Some(t), false),
        row("no-turns", None, false),
        row("hosted-no-turns", None, false),
    ];
    let hosted = [
        host("hosted-running", SessionState::Running, Some(41)),
        host("hosted-background", SessionState::Background, Some(44)),
        host("hosted-background-unread", SessionState::Background, Some(45)),
        host("hosted-background-midturn", SessionState::Background, Some(46)),
        host("hosted-idle", SessionState::Idle, Some(42)),
        host("hosted-asking", SessionState::AwaitingInput, None),
        host("hosted-no-turns", SessionState::Running, Some(43)),
    ];
    let viewed: BTreeMap<SessionId, i64> = [
        ("idle-seen", t),
        ("unread", t - 1),
        ("hosted-background", t),
        ("hosted-background-unread", t - 1),
        ("hosted-background-midturn", t - 1),
        ("hosted-idle", t),
        ("hosted-asking", t),
        ("no-turns", t),
    ]
    .map(|(id, at)| (sid(id), at))
    .into();
    let doc = status_doc(&inputs(&rows, &hosted, &viewed));
    assert_eq!(
        states(&doc),
        [
            ("hosted-asking", Indicator::Waiting, true),
            ("hosted-background", Indicator::Background, true),
            ("hosted-background-midturn", Indicator::Background, true),
            ("hosted-background-unread", Indicator::Background, true),
            ("hosted-idle", Indicator::Idle, true),
            ("hosted-no-turns", Indicator::Running, true),
            ("hosted-running", Indicator::Running, true),
            ("unread", Indicator::Unread, false),
        ]
    );
    assert!(doc.sessions["hosted-background"].background);
    assert!(doc.sessions["hosted-background-midturn"].background);
    assert!(
        doc.sessions["hosted-background-unread"].background,
        "background work stays background rather than unread until nothing is running"
    );
    assert!(!doc.sessions["hosted-running"].background);
    assert!(!doc.sessions["unread"].background);
    let running = &doc.sessions["hosted-running"];
    assert_eq!((running.window, running.last_event_at, running.provider), (Some(41), t / 1000, Provider::Claude));
    assert_eq!(running.title, "title hosted-running");
    assert!(doc.sessions["hosted-asking"].awaiting_input, "a host waiting on a card awaits input whatever the file says");
    assert!(!running.awaiting_input);
    assert_eq!(running.cwd.as_deref(), Some("/work"), "the session's own cwd wins over where its host started");
    assert!(doc.sessions["unread"].awaiting_input, "an unhosted session awaits input when its file says so");
    assert_eq!(doc.sessions["hosted-no-turns"].last_event_at, (NOW_MS - 5_000) / 1000, "no turn yet: the host's start");
    assert_eq!((doc.version, doc.updated), (1, 1_800_000_000.0));
}

#[test]
fn a_session_no_host_here_runs_is_read_out_by_cores_verdict() {
    let fresh = NOW_MS - 5_000;
    let agy = |id: &str, last: Option<i64>, awaiting: bool| SessionRow { provider: Provider::Agy, ..row(id, last, awaiting) };
    let rows = [
        row("outside-mid-turn", Some(fresh), false),
        row("outside-stale", Some(NOW_MS - 600_000), false),
        row("exited-here", Some(fresh), false),
        row("probed-newer", Some(NOW_MS - 600_000), true),
        agy("agy-running", Some(NOW_MS - 600_000), false),
        agy("agy-parked", Some(fresh), false),
        agy("agy-unheld", Some(fresh), false),
    ];
    let probe = |last: i64, awaiting: bool, holder: Option<Holder>| Probed { last_event_ms: Some(last), awaiting_input: awaiting, holder };
    let outside = Outside {
        probed: [
            ("probed-newer", probe(fresh, false, None)),
            ("agy-running", probe(NOW_MS - 600_000, false, Some(Holder::Running))),
            ("agy-parked", probe(fresh, false, Some(Holder::Parked { since_ms: NOW_MS - 2_000 }))),
        ]
        .map(|(id, p)| (sid(id), p))
        .into(),
        exited: [(sid("exited-here"), NOW_MS - 1_000)].into(),
    };
    let viewed: BTreeMap<SessionId, i64> = [(sid("agy-parked"), NOW_MS - 3_000)].into();
    let doc = status_doc(&StatusInputs { outside: &outside, ..inputs(&rows, &[], &viewed) });
    assert_eq!(
        states(&doc),
        [
            ("agy-parked", Indicator::Unread, false),
            ("agy-running", Indicator::Running, false),
            ("outside-mid-turn", Indicator::Running, false),
            ("probed-newer", Indicator::Running, false),
        ],
        "a fresh unfinished turn runs, and an old one an outside agy works on; a stale one, one a host here stopped since, \
         or an Agy one nothing holds does not"
    );
    let parked = &doc.sessions["agy-parked"];
    assert_eq!((parked.last_event_at, parked.window), (fresh / 1000, None));
    assert_eq!(doc.sessions["probed-newer"].last_event_at, fresh / 1000, "the probe's newer turn");
    assert_eq!(outside.state(&rows[0], NOW_MS), SessionState::Running, "the row a list shows");
    assert_eq!(outside.state(&rows[1], NOW_MS), SessionState::Idle);
}

#[test]
fn an_unhosted_unread_session_publishes_its_remembered_window_even_for_a_sub_second_reply() {
    let t = NOW_MS - 60_000 + 500;
    let rows = [row("reaped-unread", Some(t), true), row("same-second-unread", Some(t), true)];
    let viewed: BTreeMap<SessionId, i64> = [(sid("reaped-unread"), t - 10_000), (sid("same-second-unread"), t - 1)].into();
    let windows: BTreeMap<SessionId, i64> = [(sid("reaped-unread"), 44686), (sid("same-second-unread"), 45445)].into();
    let doc = status_doc(&StatusInputs { windows: &windows, ..inputs(&rows, &[], &viewed) });
    assert_eq!(
        (doc.sessions["reaped-unread"].state, doc.sessions["reaped-unread"].hosted, doc.sessions["reaped-unread"].window),
        (Indicator::Unread, false, Some(44686))
    );
    assert_eq!(
        (doc.sessions["same-second-unread"].state, doc.sessions["same-second-unread"].window),
        (Indicator::Unread, Some(45445)),
        "a reply in the same second as last_viewed still reads as unread"
    );
}

#[test]
fn a_hosted_session_discovery_has_not_listed_yet_is_published_from_its_host() {
    let viewed = BTreeMap::new();
    let hosted = [host("fresh", SessionState::Running, Some(7))];
    let doc = status_doc(&inputs(&[], &hosted, &viewed));
    let fresh = &doc.sessions["fresh"];
    assert_eq!((fresh.state, fresh.hosted, fresh.window), (Indicator::Running, true, Some(7)));
    assert_eq!((fresh.cwd.as_deref(), fresh.provider, fresh.last_event_at), (Some("/host"), Provider::Agy, (NOW_MS - 5_000) / 1000));
    let json = serde_json::to_value(&doc).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(json["sessions"]["fresh"]["state"], "running", "the wire is snake_case");
}

#[test]
fn the_file_is_rewritten_only_when_what_consumers_see_changes() {
    let dir = temp();
    let path = dir.path().join("session-status.json");
    let mut publisher = StatusPublisher::new(&path);
    let viewed = BTreeMap::new();
    let hosted = [host("s", SessionState::Running, None)];
    let mut tick = |hosted: &[HostedSession], now_ms: i64| {
        let inputs = StatusInputs { now_ms, ..inputs(&[], hosted, &viewed) };
        publisher.tick(&inputs).unwrap_or_else(|e| panic!("tick: {e}"))
    };
    assert_eq!(tick(&hosted, NOW_MS), Published::Wrote);
    let first = read(&path);
    assert_eq!(tick(&hosted, NOW_MS + 3_000), Published::Unchanged, "a newer `updated` alone never rewrites");
    assert_eq!(read(&path), first);
    assert_eq!(tick(&[host("s", SessionState::Idle, None)], NOW_MS + 6_000), Published::Wrote);
    let doc: StatusDoc = serde_json::from_str(&read(&path)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((doc.sessions["s"].state, doc.updated), (Indicator::Idle, 1_800_000_006.0));
    assert_eq!(names_in(dir.path()), ["session-status.json"], "no temp file is left");
}

#[test]
fn turning_publishing_off_removes_only_a_file_this_process_wrote() {
    let dir = temp();
    let path = dir.path().join("session-status.json");
    let viewed = BTreeMap::new();
    let hosted = [host("s", SessionState::Running, None)];
    let on = inputs(&[], &hosted, &viewed);
    let off = StatusInputs { publish: false, ..inputs(&[], &hosted, &viewed) };

    write(&path, "another process's file");
    let mut fresh = StatusPublisher::new(&path);
    assert_eq!(fresh.tick(&off).unwrap_or_else(|e| panic!("{e}")), Published::Off);
    assert!(!fresh.unpublish().unwrap_or_else(|e| panic!("{e}")));
    assert_eq!(read(&path), "another process's file");

    let mut publisher = StatusPublisher::new(&path);
    assert_eq!(publisher.tick(&on).unwrap_or_else(|e| panic!("{e}")), Published::Wrote);
    assert_eq!(publisher.tick(&off).unwrap_or_else(|e| panic!("{e}")), Published::Removed);
    assert!(!path.exists());
    assert_eq!(publisher.tick(&off).unwrap_or_else(|e| panic!("{e}")), Published::Off);
    assert_eq!(publisher.tick(&on).unwrap_or_else(|e| panic!("{e}")), Published::Wrote, "turning it back on publishes at once");
    assert!(publisher.unpublish().unwrap_or_else(|e| panic!("{e}")), "the exit removes it");
    assert!(!path.exists());
}

#[test]
fn a_file_another_writer_replaced_since_this_process_wrote_is_left_alone() {
    let dir = temp();
    let path = dir.path().join("session-status.json");
    let viewed = BTreeMap::new();
    let hosted = [host("s", SessionState::Running, None)];
    let on = inputs(&[], &hosted, &viewed);
    let off = StatusInputs { publish: false, ..inputs(&[], &hosted, &viewed) };

    let mut publisher = StatusPublisher::new(&path);
    assert_eq!(publisher.tick(&on).unwrap_or_else(|e| panic!("{e}")), Published::Wrote);
    write(&path, "another instance's newer file");
    assert_eq!(publisher.tick(&off).unwrap_or_else(|e| panic!("{e}")), Published::Off, "turning it off leaves it");
    assert_eq!(read(&path), "another instance's newer file");

    assert_eq!(publisher.tick(&on).unwrap_or_else(|e| panic!("{e}")), Published::Wrote);
    write(&path, "another instance's newer file");
    assert!(!publisher.unpublish().unwrap_or_else(|e| panic!("{e}")), "the exit leaves it too");
    assert_eq!(read(&path), "another instance's newer file");
}

#[test]
fn attached_workers_publish_live_activity_but_only_promoted_workers_can_be_unread() {
    let t = NOW_MS - 1_000;
    let worker = |id: &str, finished| SessionRow { spawned_by: Some(sid("owner")), ..row(id, Some(t), finished) };
    let rows = [
        row("owner", Some(t), true),
        worker("cold", true),
        worker("warm", true),
        worker("running", false),
        worker("outside", false),
        worker("asking", true),
        worker("background", true),
        worker("kept-cold", true),
        worker("kept-warm", true),
    ];
    let viewed = rows.iter().map(|r| (r.id.clone(), t - 1)).collect();
    let hosted = [
        host("warm", SessionState::Idle, None),
        host("running", SessionState::Running, None),
        host("asking", SessionState::AwaitingInput, None),
        host("background", SessionState::Background, None),
        host("kept-warm", SessionState::Idle, None),
    ];
    let mut meta = MetaDoc::default();
    for id in ["kept-cold", "kept-warm"] {
        meta.sessions.entry(id.into()).or_default().promoted = true;
    }
    let workers = WorkerGraph::new(&rows, &meta);
    let doc = status_doc(&StatusInputs { workers: &workers, ..inputs(&rows, &hosted, &viewed) });
    assert_eq!(
        states(&doc),
        [
            ("asking", Indicator::Waiting, true),
            ("background", Indicator::Background, true),
            ("kept-cold", Indicator::Unread, false),
            ("kept-warm", Indicator::Unread, true),
            ("outside", Indicator::Running, false),
            ("owner", Indicator::Unread, false),
            ("running", Indicator::Running, true),
            ("warm", Indicator::Idle, true),
        ]
    );
}

#[test]
fn a_question_the_cli_does_not_wait_on_reads_waiting_running_or_read_and_a_worker_s_is_its_supervisor_s() {
    let t = NOW_MS - 60_000;
    let worker = SessionRow { spawned_by: Some(sid("hosted")), ..row("worker", Some(t), true) };
    let rows = [row("hosted", Some(t), false), row("read", Some(t), true), worker, row("quiet", Some(t), true)];
    let hosted = [host("hosted", SessionState::Running, None)];
    let viewed: BTreeMap<SessionId, i64> = ["hosted", "read", "worker", "quiet"].map(|id| (sid(id), t)).into();
    let asking = BTreeSet::from(["hosted", "read", "worker"].map(sid));
    let workers = WorkerGraph::new(&rows, &MetaDoc::default());
    let doc = status_doc(&StatusInputs { asking: &asking, workers: &workers, ..inputs(&rows, &hosted, &viewed) });
    assert_eq!(states(&doc), [("hosted", Indicator::Waiting, true), ("read", Indicator::Waiting, false)]);
    assert!(doc.sessions.values().all(|s| s.awaiting_input));
}

#[test]
fn an_archived_session_is_never_unread_and_still_says_what_runs() {
    let t = NOW_MS - 60_000;
    let rows = [row("cold", Some(t), true), row("warm", Some(t), true), row("working", Some(t), false), row("shown", Some(t), true)];
    let viewed = rows.iter().map(|r| (r.id.clone(), t - 1)).collect();
    let hosted = [host("warm", SessionState::Idle, None), host("working", SessionState::Running, None)];
    let archived = BTreeSet::from(["cold", "warm", "working"].map(sid));
    let doc = status_doc(&StatusInputs { archived: &archived, ..inputs(&rows, &hosted, &viewed) });
    assert_eq!(states(&doc), [("shown", Indicator::Unread, false), ("warm", Indicator::Idle, true), ("working", Indicator::Running, true)]);
}
