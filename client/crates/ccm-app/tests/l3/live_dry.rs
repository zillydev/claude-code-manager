//! The L4 fork-and-find walk's script dry-runs on the store fixtures through the same realtime spawn, so a key it waits
//! on or presses that no view draws fails here, offline, before a live walk spends a model turn on it. The new-session
//! walks run only live (`make test-client-live`): a replayed CLI writes no session file, so the session it starts never
//! lists.

use ccm_core::real::live_log::SHUT_DOWN;
use ccm_core::store::{DiscoverCache, Roots, SessionFile, Store};
use ccm_domain::backend::transcript::Transcript;

use crate::support::live::{Backend, FIRST, LAST, LiveJob, RUN, SESSION, find_count, hit_sessions, last_row, reply_row, spawn_live};
use crate::support::{Seed, TALL, claim, fixtures};

/// The session the fork-and-find walk forks: `claude-edit-diff`, whose replies say `sum_two`.
const FORKED: &str = "claude-edit-diff";

/// `FORKED`'s transcript as the store reads it from a layout of the fixtures of its own.
fn forked_transcript() -> (String, Transcript) {
    let dir = claim("dry-fork-find-store");
    let ids = fixtures::lay_out(&dir);
    let store = Store::new(Roots { claude: Some(dir.join("claude")), agy: None }, DiscoverCache::in_memory());
    let rows = store.discover().unwrap_or_else(|e| panic!("discovering the fixtures: {e}")).rows;
    let id = ids[FORKED].clone();
    let row = rows.iter().find(|r| r.id.as_str() == id).unwrap_or_else(|| panic!("discovery lists no {FORKED}"));
    (id, store.open(&SessionFile::from(row), None).unwrap_or_else(|e| panic!("opening {FORKED}: {e}")).transcript)
}

#[test]
fn the_live_fork_and_find_walk_resolves_its_keys_on_the_fixtures() {
    let (id, transcript) = forked_transcript();
    let tokens = [(RUN, "sum_two".to_owned()), (SESSION, id), (FIRST, reply_row(&transcript)), (LAST, last_row(&transcript))];
    let job = LiveJob {
        name: "dry-fork-find",
        script: "live-fork-find.json",
        at: "end",
        backend: Backend::Fixtures(Seed::FIXTURES),
        size: Some(TALL),
        tokens: &tokens,
        actions: &[],
        unwaited: &[],
    };
    let run = spawn_live(&job);
    run.reached(&["start", "shown", "opened", "forked", "searching", "found", "end"]);
    assert!(find_count(&run.tree) >= 1, "find counted its hits: {:?}", run.tree.text("find-count"));
    assert!(hit_sessions(&run.tree) >= 1, "find drew a session's header");
    let shutdowns = run.stderr.iter().filter(|l| l.starts_with(SHUT_DOWN)).count();
    assert_eq!(shutdowns, 1, "the walk's quit_request found nothing running and stopped the backend once: {:?}", run.stderr);
}
