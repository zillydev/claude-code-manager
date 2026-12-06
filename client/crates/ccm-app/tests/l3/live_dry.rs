//! The L4 walks' scripts dry-run on the fake through the same realtime spawn, so a key they wait on or press that no
//! view draws fails here, offline, before a walk on the lanes spends a model turn on it. The fake plays a whole echo
//! within one frame, so the new-session walks pass `activity-line` unwaited and run to `followed` (no Stop could land
//! after it); the fork-and-find walk runs whole.

use ccm_core::fake::{SHUTDOWN_MARK, scenario_data};
use ccm_domain::SessionId;

use crate::support::claim;
use crate::support::live::{
    Backend, CWD, FIRST, LAST, LIVE_FORKED, LIVE_GROUP, LIVE_REKEYED, LIVE_SESSION, LIVE_SHUT_DOWN, LiveJob, RUN, SESSION, find_count,
    hit_sessions, last_row, reply_row, spawn_live,
};

/// `long-session`'s 2,000-turn session.
const LONG: &str = "00000a01-5e55-4000-8000-000000000a01";

#[test]
fn the_live_new_session_walks_resolve_their_keys_on_the_fake() {
    let walks = [("dry-claude", "live-claude.json", "idle"), ("dry-agy", "live-agy.json", "agy-rekey")];
    std::thread::scope(|scope| {
        let runs: Vec<_> = walks
            .iter()
            .map(|&(name, script, scenario)| {
                scope.spawn(move || {
                    let folder = claim(&format!("{name}-cwd"));
                    let cwd = folder.canonicalize().unwrap_or_else(|e| panic!("{name}: {e}"));
                    let tokens = [(RUN, "dryrun".to_owned()), (CWD, cwd.display().to_string())];
                    let job = LiveJob {
                        name,
                        script,
                        at: "followed",
                        backend: Backend::Fake(scenario),
                        size: None,
                        tokens: &tokens,
                        actions: &[],
                        unwaited: &["activity-line"],
                    };
                    (spawn_live(&job), cwd)
                })
            })
            .collect();
        for handle in runs {
            let (run, cwd) = handle.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
            run.reached(&["start", "created", "asked", "replied", "asked-again", "followed"]);
            let texts: Vec<&str> = run.tree.0.iter().filter(|e| !e.exiting).filter_map(|e| e.text.as_deref()).collect();
            for prompt in ["Reply with exactly: ok dryrun", "Reply with exactly: after dryrun"] {
                assert!(texts.contains(&prompt), "{}: {prompt:?} went out: {texts:?}", run.name);
            }
            let header = run.tree.texts_under("session-header");
            let folder = cwd.file_name().and_then(|f| f.to_str()).unwrap_or_default();
            assert!(header.contains(&folder), "{}: the session started in the typed folder {folder:?}: {header:?}", run.name);
            // Turn 1's ended row stays drawn until another turn begins, so only the follow-up's own echo shows it ran.
            let echo = "Echo: Reply with exactly: after dryrun";
            assert!(texts.iter().any(|t| t.contains(echo)), "{}: the follow-up's turn replied {echo:?}: {texts:?}", run.name);
        }
    });
}

#[test]
fn the_live_fork_and_find_walk_resolves_its_keys_on_the_fake() {
    let data = scenario_data("long-session").unwrap_or_else(|| panic!("no long-session scenario"));
    let id = SessionId::new(LONG).unwrap_or_else(|e| panic!("{e:?}"));
    let transcript = data.transcripts.get(&id).unwrap_or_else(|| panic!("long-session has no {LONG}"));
    let tokens = [(RUN, "migrated".to_owned()), (SESSION, LONG.to_owned()), (FIRST, reply_row(transcript)), (LAST, last_row(transcript))];
    let job = LiveJob {
        name: "dry-fork-find",
        script: "live-fork-find.json",
        at: "end",
        backend: Backend::Fake("long-session"),
        size: None,
        tokens: &tokens,
        actions: &[],
        unwaited: &[],
    };
    let run = spawn_live(&job);
    run.reached(&["start", "shown", "opened", "forked", "searching", "found", "end"]);
    assert!(find_count(&run.tree) >= 1, "find counted its hits: {:?}", run.tree.text("find-count"));
    assert!(hit_sessions(&run.tree) >= 1, "find drew a session's header");
    let shutdowns = run.stderr.iter().filter(|l| *l == SHUTDOWN_MARK).count();
    assert_eq!(shutdowns, 1, "the walk's quit_request found nothing running and stopped the backend once: {:?}", run.stderr);
}

/// The harness reads the binary's `ccm-live:` lines by these prefixes, so each must be one of `src/live.rs`'s strings.
#[test]
fn the_harness_reads_the_lines_the_live_backend_writes() {
    let source = include_str!("../../src/live.rs");
    for line in [LIVE_SESSION, LIVE_REKEYED, LIVE_FORKED, LIVE_GROUP, LIVE_SHUT_DOWN] {
        assert!(source.contains(&format!("&str = \"{line}\";")), "src/live.rs writes no {line:?}");
    }
}
