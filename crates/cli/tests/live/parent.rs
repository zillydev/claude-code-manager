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
    assert_eq!(
        spawn_parent(&env, &both, &["--parent", "mine"]).as_deref(),
        Some("mine")
    );
    assert_eq!(spawn_parent(&env, &[], &[]), None);
}

/// The service sets it on each command a session runs, while the session's `CCM_SESSION_ID` is that of the last terminal
/// to open it.
#[test]
fn spawn_nests_under_the_opencode_session_whose_command_it_is() {
    let env = Env::sandboxed();
    let vars = [("CCM_SESSION_ID", "outer"), ("OPENCODE_SESSION_ID", "ses_d43e4c2d8ffe7y0FRdesX63X7G")];
    assert_eq!(spawn_parent(&env, &vars, &[]).as_deref(), Some("ses_d43e4c2d8ffe7y0FRdesX63X7G"));
}
