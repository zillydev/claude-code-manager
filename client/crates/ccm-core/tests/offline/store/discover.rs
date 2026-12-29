//! Discovery lists both providers' sessions as full rows through one shared cache, and its signature changes only when
//! a session does.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use ccm_core::persist::{Outside, Probed};
use ccm_core::store::{ACTIVITY_SECS, DiscoverCache, Roots, Store};
use ccm_domain::{Provider, SessionState};
use claude_code_manager_core::session::status::RUNNING_STALE_SECS;
use claude_code_manager_core::store::agy::testkit::{Fixture, SummaryFixture, write_summaries};
use claude_code_manager_core::store::paths::short_id;
use serde_json::json;

use super::{RICH, RICH_ID, append, line, row, rows, store, temp, user, write_session};
use crate::sid;

const PLAIN: &str = include_str!("../../fixtures/claude/projects/-tmp-demo/11111111-1111-4111-8111-111111111111.jsonl");
const PLAIN_ID: &str = "11111111-1111-4111-8111-111111111111";

#[test]
fn both_providers_list_as_full_rows_newest_first() {
    let (_tmp, dir) = temp();
    let (claude, agy) = (dir.join("claude"), dir.join("agy"));
    write_session(&claude, "-work-app", RICH_ID, RICH);
    write_session(&claude, "-tmp-demo", PLAIN_ID, PLAIN);
    let cid = uuid::Uuid::new_v4();
    let mut session = Fixture::new(&agy, cid, "/work/agy-app");
    session.user("hi there").planner("hello", &[]);
    let files = session.write();
    write_summaries(&agy, &[SummaryFixture { id: cid, title: "Greeting", workspace: "/work/agy-app", ..Default::default() }]);

    let found = store(Some(&claude), Some(&agy)).discover().unwrap_or_else(|e| panic!("discover: {e}"));
    assert!(found.warnings.is_empty(), "{:?}", found.warnings);
    assert_eq!(found.rows.len(), 3);
    assert!(found.rows.windows(2).all(|w| w[0].mtime_ms >= w[1].mtime_ms), "newest first");
    assert!(found.tools.iter().any(|(name, n)| name == "Bash" && *n == 1), "{:?}", found.tools);

    let rich = row(&found.rows, RICH_ID);
    assert_eq!((rich.provider, rich.state, rich.project.as_str()), (Provider::Claude, SessionState::Idle, "app"));
    assert_eq!(rich.cwd.as_deref(), Some("/work/app"));
    assert_eq!(rich.file_path, claude.join("projects/-work-app").join(format!("{RICH_ID}.jsonl")).display().to_string());
    assert_eq!((rich.title.as_str(), rich.latest_prompt.as_deref()), ("Thanks", Some("Thanks")));
    assert_eq!(rich.last_event_ms, Some(1_796_032_815_000), "the last turn, 10:00:15");
    assert!(rich.mtime_ms > 1_796_032_815_000, "a file just written");
    assert!(rich.awaiting_input, "it ends on a finished reply");
    assert_eq!(rich.total_tokens, 205);
    assert_eq!(rich.lineage, Default::default());

    let agy_row = row(&found.rows, &cid.to_string());
    assert_eq!((agy_row.provider, agy_row.title.as_str(), agy_row.project.as_str()), (Provider::Agy, "Greeting", "agy-app"));
    assert_eq!(agy_row.file_path, files.db.display().to_string());
    assert_eq!(agy_row.latest_prompt.as_deref(), Some("hi there"));
    assert!(agy_row.has_generated_title && !rich.has_generated_title, "a prompt is no title");
}

#[test]
fn rows_carry_the_sessions_latest_git_branch() {
    let (_tmp, dir) = temp();
    let (claude, agy) = (dir.join("claude"), dir.join("agy"));
    let id = "cccccccc-3333-4333-8333-000000000003";
    let on = |branch: &str, text: &str| {
        let mut v = user(text);
        v["gitBranch"] = branch.into();
        v
    };
    let lines = [line(on("main", "start"), id, 1, None, 0), line(on("feat-x", "carry on"), id, 2, Some(1), 1)].concat();
    write_session(&claude, "-work-app", id, &lines);
    write_session(&claude, "-work-app", RICH_ID, RICH);
    let cid = uuid::Uuid::new_v4();
    let mut session = Fixture::new(&agy, cid, "/work/agy-app");
    session.git_branch = Some("feat/agy".to_owned());
    session.user("hi there").planner("hello", &[]);
    session.write();

    let found = rows(&store(Some(&claude), Some(&agy)));
    assert_eq!(row(&found, id).git_branch.as_deref(), Some("feat-x"), "the most recent branch");
    assert_eq!(row(&found, RICH_ID).git_branch, None, "no line names one");
    assert_eq!(row(&found, &cid.to_string()).git_branch.as_deref(), Some("feat/agy"), "Agy's from its workspace");
}

#[test]
fn the_signature_moves_only_when_a_session_changes() {
    let (_tmp, root) = temp();
    let path = write_session(&root, "-work-app", RICH_ID, RICH);
    let store = store(Some(&root), None);
    let before = store.signature();
    assert_eq!(store.signature(), before, "reading changes nothing");
    append(&path, &line(user("more"), RICH_ID, 0x20, Some(16), 1));
    assert_ne!(store.signature(), before);
    let after = store.signature();
    write_session(
        &root,
        "-work-other",
        "cccccccc-3333-4333-8333-000000000003",
        &line(user("x"), "cccccccc-3333-4333-8333-000000000003", 1, None, 0),
    );
    assert_ne!(store.signature(), after, "a new session");
}

#[test]
fn a_root_that_fails_while_another_reads_is_a_warning() {
    let (_tmp, dir) = temp();
    let claude = dir.join("claude");
    write_session(&claude, "-work-app", RICH_ID, RICH);
    let agy = dir.join("not-a-dir");
    std::fs::write(&agy, "").unwrap_or_else(|e| panic!("{e}"));
    let found = store(Some(&claude), Some(&agy)).discover().unwrap_or_else(|e| panic!("discover: {e}"));
    assert_eq!(found.rows.len(), 1);
    assert!(!found.warnings.is_empty(), "the unreadable Agy root is reported");
    assert!(store(None, Some(&agy)).discover().is_err(), "with no root readable, discovery fails");
}

#[test]
fn a_cache_in_an_explicit_dir_is_written_there_and_reused() {
    let (_tmp, dir) = temp();
    let claude = dir.join("claude");
    write_session(&claude, "-work-app", RICH_ID, RICH);
    let cache = DiscoverCache::in_dir(&dir.join("cache"));
    let path = cache.db_path().unwrap_or_else(|| panic!("a cache in a dir has a file"));
    let store = Store::new(Roots { claude: Some(claude), ..Roots::default() }, cache);
    assert_eq!(rows(&store).len(), 1);
    assert!(path.is_file() && path.starts_with(&dir), "{}", path.display());
    assert_eq!(rows(&store).len(), 1, "a second discover reads the cached entry");
}

#[test]
fn activity_reports_recently_touched_sessions() {
    let (_tmp, root) = temp();
    write_session(&root, "-work-app", RICH_ID, RICH);
    let store = store(Some(&root), None);
    let seen = store.activity();
    let rich = seen.iter().find(|a| a.session.as_str() == RICH_ID).unwrap_or_else(|| panic!("{seen:?}"));
    assert_eq!((rich.last_event_ms, rich.awaiting_input, rich.external), (Some(1_796_032_815_000), true, None));
}

#[test]
fn the_activity_window_is_cores_running_window() {
    assert_eq!(i64::try_from(ACTIVITY_SECS), Ok(RUNNING_STALE_SECS));
}

/// A turn stopped on a long tool call, its file last written `quiet` ago.
#[test]
fn a_session_has_one_short_name_in_the_app_and_the_cli() {
    for id in [RICH_ID, "ses_0d43eb1c2ffeAbCdEfGhIjKlMn", "ses_0d43eb1c", "ses_0d4", "agy_1"] {
        assert_eq!(sid(id).short(), short_id(id, []), "{id}");
    }
}

fn mid_turn(root: &std::path::Path, id: &str, quiet: Duration) {
    let call = json!({
        "type": "assistant",
        "message": { "id": "msg_call", "role": "assistant", "stop_reason": "tool_use",
                     "content": [{ "type": "tool_use", "id": "toolu_1", "name": "Bash", "input": { "command": "make test" } }] },
    });
    let path = write_session(root, "-work-app", id, &[line(user("run the suite"), id, 1, None, 0), line(call, id, 2, Some(1), 1)].concat());
    let file = std::fs::File::options().write(true).open(&path).unwrap_or_else(|e| panic!("{e}"));
    file.set_modified(SystemTime::now() - quiet).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_quiet_unfinished_turn_is_probed_and_runs_until_core_calls_it_stale() {
    let (_tmp, root) = temp();
    let (quiet, stale) = ("dddddddd-4444-4444-8444-000000000004", "eeeeeeee-5555-4555-8555-000000000005");
    let stale_secs = ACTIVITY_SECS + 20;
    mid_turn(&root, quiet, Duration::from_secs(120));
    mid_turn(&root, stale, Duration::from_secs(stale_secs));
    let store = store(Some(&root), None);

    let probed: BTreeMap<_, _> = store
        .activity()
        .into_iter()
        .map(|a| (a.session, Probed { last_event_ms: a.last_event_ms, awaiting_input: a.awaiting_input, holder: None }))
        .collect();
    let ids: Vec<&str> = probed.keys().map(|s| s.as_str()).collect();
    assert_eq!(ids, [quiet], "a file quiet for 120 s is probed; one quiet past core's window is not");
    let outside = Outside { probed, exited: BTreeMap::new() };
    let found = rows(&store);
    let state_after = |id: &str, secs: u64| {
        let row = row(&found, id);
        let at = row.last_event_ms.unwrap_or_else(|| panic!("{id} has a turn"));
        outside.state(row, at + i64::try_from(secs * 1000).unwrap_or(i64::MAX))
    };
    assert_eq!(state_after(quiet, 120), SessionState::Running);
    assert_eq!(state_after(stale, stale_secs), SessionState::Idle);
}

#[test]
fn the_store_and_its_tails_cross_threads() {
    fn shared<T: Send + Sync>() {}
    fn sent<T: Send>() {}
    shared::<Store>();
    sent::<ccm_core::store::Tail>();
    sent::<ccm_core::store::Follower>();
}
