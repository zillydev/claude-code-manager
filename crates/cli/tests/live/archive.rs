//! `ccm session archive` and `unarchive` as a shell runs them, and how `ccm sessions list` and the readers then see the
//! sessions.

use claude_code_manager_orch::protocol::Response;

use crate::{stderr, stdout, Env};

const OLD: &str = "aaaaaaaa-1111-4000-8000-000000000000";
const OTHER: &str = "bbbbbbbb-1111-4000-8000-000000000000";
const WORKING: &str = "cccccccc-1111-4000-8000-000000000000";

/// A Claude Code session whose prompt came at `when`, answered unless it still works.
fn session(env: &Env, id: &str, when: chrono::DateTime<chrono::Utc>, answered: bool) {
    let line = |n: u32, kind: &str, message: serde_json::Value| {
        let tag = &id[..4];
        serde_json::json!({
            "type": kind, "uuid": format!("{tag}{n:04}-0000-4000-8000-000000000000"), "sessionId": id, "cwd": env.work(),
            "parentUuid": (n > 1).then(|| format!("{tag}{:04}-0000-4000-8000-000000000000", n - 1)),
            "timestamp": when.to_rfc3339_opts(chrono::SecondsFormat::Millis, true), "isSidechain": false, "message": message,
        })
        .to_string()
    };
    let mut lines = vec![line(1, "user", serde_json::json!({ "role": "user", "content": format!("ask {id}") }))];
    if answered {
        let text = serde_json::json!([{ "type": "text", "text": "done" }]);
        lines.push(line(
            2,
            "assistant",
            serde_json::json!({ "id": "m", "role": "assistant", "model": "claude-sonnet-5-6", "stop_reason": "end_turn", "content": text }),
        ));
    }
    let project = env.path("claude/projects/-work");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{id}.jsonl")), lines.join("\n") + "\n").unwrap();
}

fn sandbox() -> Env {
    let env = Env::sandboxed();
    let long_ago = "2026-12-30T10:00:00Z".parse().unwrap();
    session(&env, OLD, long_ago, true);
    session(&env, OTHER, long_ago, true);
    env
}

fn listed(env: &Env, flags: &[&str]) -> Vec<String> {
    let cache = env.path("cache").display().to_string();
    let out = env.run(&[&["--cache-dir", &cache, "sessions", "list", "--ids"], flags].concat());
    assert!(out.status.success(), "{}", stderr(&out));
    let mut ids: Vec<String> = stdout(&out).lines().map(str::to_owned).collect();
    ids.sort();
    ids
}

#[test]
fn an_archived_session_leaves_the_list_but_no_reader() {
    let env = sandbox();
    let out = env.run(&["session", "archive", "aaaaaaaa"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out), format!("archived {OLD}\n"));
    assert_eq!(listed(&env, &[]), [OTHER]);
    assert_eq!(listed(&env, &["--archived"]), [OLD]);
    assert_eq!(listed(&env, &["--all"]), [OLD, OTHER]);
    assert_eq!(listed(&env, &["--session", "aaaaaaaa"]), [OLD], "named outright, it is there");
    for reader in ["read", "outline"] {
        let out = env.run(&["session", reader, "aaaaaaaa"]);
        assert!(out.status.success() && !stdout(&out).is_empty(), "{reader}: {}", stderr(&out));
    }
    // A turn from a terminal, with no daemon to hear of it, shows it again.
    session(&env, OLD, chrono::Utc::now() + chrono::Duration::minutes(1), true);
    assert_eq!(listed(&env, &[]), [OLD, OTHER]);
}

#[test]
fn ids_come_from_stdin_and_a_file_and_unarchive_undoes_it() {
    let env = sandbox();
    let out = env.run_with_stdin(&["session", "archive", "-"], &format!("{OLD} # done\n{OTHER}\n"));
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(listed(&env, &[]).is_empty());
    let ids = env.path("ids");
    std::fs::write(&ids, format!("{OLD}\n{OTHER}\n")).unwrap();
    let (code, answer) = env.json(&["session", "unarchive", "--file", &ids.display().to_string()]);
    let back = Response::Archived { sessions: vec![OLD.into(), OTHER.into()], archived: false };
    assert_eq!((code, answer), (0, back));
    assert_eq!(listed(&env, &[]), [OLD, OTHER]);
}

#[test]
fn a_session_at_work_refuses_the_request_and_json_says_so_on_stdout() {
    let env = sandbox();
    session(&env, WORKING, chrono::Utc::now(), false);
    let out = env.run(&["session", "archive", OLD, WORKING]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains(&format!("session {WORKING} was not archived: it is still working")), "{}", stderr(&out));
    let (code, refused) = env.json(&["session", "archive", OLD, WORKING]);
    assert!(code == 1 && matches!(&refused, Response::Error { code: 1, .. }), "{refused:?}");
    assert_eq!(listed(&env, &["--archived"]), [] as [&str; 0], "and the other one stays");
}
