//! `spawn` nests a worker under the session the caller runs in, read from the caller's harness, unless `--parent` names one.

use claude_code_manager_orch::protocol::Response;

use crate::{stderr, stdout, Env};

fn spawn_parent(env: &Env, vars: &[(&str, &str)], extra: &[&str]) -> Option<String> {
    let mut args = vec!["session", "spawn", "--provider", "claude"];
    args.extend_from_slice(extra);
    args.push("hello");
    let mut command = env.ccm(&args);
    for (k, v) in vars {
        command.env(k, v);
    }
    let out = command.stdin(std::process::Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{vars:?}: {}", stderr(&out));
    let id = stdout(&out).trim().to_owned();
    let (_, listing) = env.json(&["session", "ls"]);
    let Response::Listing(listing) = listing else {
        panic!("{listing:?}")
    };
    let row = listing.sessions.into_iter().find(|r| r.session == id);
    row.unwrap_or_else(|| panic!("{id} not listed")).parent
}

#[test]
fn spawn_nests_under_the_callers_agy_or_codex_session_and_an_explicit_parent_wins() {
    let env = Env::sandboxed();
    let both = [
        ("ANTIGRAVITY_CONVERSATION_ID", "agy-conv"),
        ("CODEX_THREAD_ID", "codex-thread"),
    ];
    assert_eq!(spawn_parent(&env, &both, &[]).as_deref(), Some("agy-conv"));
    let blank_agy = [
        ("ANTIGRAVITY_CONVERSATION_ID", "  "),
        ("CODEX_THREAD_ID", "codex-thread"),
    ];
    assert_eq!(
        spawn_parent(&env, &blank_agy, &[]).as_deref(),
        Some("codex-thread")
    );
    assert_eq!(spawn_parent(&env, &[], &[]), None);
    let mine = stored(&env, "aaaaaaaa-1111-0000-0000-000000000000");
    assert_eq!(spawn_parent(&env, &both, &["--parent", &mine]), Some(mine));
}

/// A Claude Code session with this id in the sandbox's store.
fn stored(env: &Env, id: &str) -> String {
    let project = env.path("claude/projects/-elsewhere");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{id}.jsonl")), "").unwrap();
    id.to_owned()
}

#[test]
fn a_parent_named_by_a_prefix_is_recorded_under_its_full_id() {
    let env = Env::sandboxed();
    let parent = stored(&env, "aaaaaaaa-1111-0000-0000-000000000000");
    stored(&env, "aaaaaaaa-2222-0000-0000-000000000000");
    let named = spawn_parent(&env, &[], &["--parent", "aaaaaaaa-1"]);
    assert_eq!(named.as_deref(), Some(parent.as_str()));
    let recorded = std::fs::read_to_string(env.path("config/spawn-parents.json")).unwrap();
    let recorded: serde_json::Value = serde_json::from_str(&recorded).unwrap();
    let parents = recorded["parents"].as_object().unwrap();
    assert_eq!(parents.values().collect::<Vec<_>>(), [&parent], "{recorded}");

    for (typed, why) in [("aaaaaaaa", "matches 2 sessions"), ("ffffffff", "not found")] {
        let out = env.run(&["session", "spawn", "--provider", "claude", "--parent", typed, "hello"]);
        assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
        assert!(stderr(&out).contains("--parent: ") && stderr(&out).contains(why), "{}", stderr(&out));
    }
}

/// The service sets it on each command a session runs, while the session's `CCM_SESSION_ID` is that of the last terminal
/// to open it.
#[test]
fn spawn_nests_under_the_opencode_session_whose_command_it_is() {
    let env = Env::sandboxed();
    let vars = [("CCM_SESSION_ID", "outer"), ("OPENCODE_SESSION_ID", "ses_d43e4c2d8ffe7y0FRdesX63X7G")];
    assert_eq!(spawn_parent(&env, &vars, &[]).as_deref(), Some("ses_d43e4c2d8ffe7y0FRdesX63X7G"));
}
