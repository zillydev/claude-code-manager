//! `ccm session fork` as a shell runs it: the bare id on stdout, where the copy ends on stderr, and whose it is.

use claude_code_manager_orch::protocol::{Response, State};

use crate::{stderr, stdout, Env};

const SOURCE: &str = "aaaaaaaa-1111-4000-8000-000000000000";

/// A Claude Code session of a finished turn, then a prompt whose call still runs.
fn source(env: &Env) {
    let line = |n: u32, kind: &str, message: serde_json::Value| {
        let parent = (n > 1).then(|| format!("{:08x}-0000-4000-8000-000000000000", n - 1));
        serde_json::json!({
            "type": kind, "uuid": format!("{n:08x}-0000-4000-8000-000000000000"), "parentUuid": parent, "sessionId": SOURCE,
            "cwd": env.work(), "timestamp": format!("2026-12-30T10:00:0{n}Z"), "isSidechain": false, "effort": "high", "message": message,
        })
        .to_string()
    };
    let reply = |stop: &str, block: serde_json::Value| serde_json::json!({ "id": stop, "role": "assistant", "model": "claude-sonnet-5-6", "stop_reason": stop, "content": [block] });
    let lines = [
        line(
            1,
            "user",
            serde_json::json!({ "role": "user", "content": "one" }),
        ),
        line(
            2,
            "assistant",
            reply(
                "end_turn",
                serde_json::json!({ "type": "text", "text": "first" }),
            ),
        ),
        line(
            3,
            "user",
            serde_json::json!({ "role": "user", "content": "two" }),
        ),
        line(
            4,
            "assistant",
            reply(
                "tool_use",
                serde_json::json!({ "type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {} }),
            ),
        ),
    ];
    let project = env.path("claude/projects/-work");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join(format!("{SOURCE}.jsonl")),
        lines.join("\n") + "\n",
    )
    .unwrap();
}

fn parent_of(env: &Env, id: &str) -> Option<String> {
    let (_, listing) = env.json(&["session", "ls"]);
    let Response::Listing(listing) = listing else {
        panic!("{listing:?}")
    };
    let row = listing.sessions.into_iter().find(|r| r.session == id);
    let row = row.unwrap_or_else(|| panic!("{id} not listed"));
    assert_eq!(row.state, State::Cold);
    row.parent
}

#[test]
fn a_fork_prints_its_bare_id_says_where_it_ends_and_takes_a_prompt() {
    let env = Env::sandboxed();
    source(&env);
    let out = env.run(&["session", "fork", "aaaaaaaa", "--name", "retry"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let printed = stdout(&out);
    let id = printed.trim_end();
    assert!(
        uuid::Uuid::parse_str(id).is_ok() && printed == format!("{id}\n"),
        "{printed:?}"
    );
    assert_eq!(
        stderr(&out),
        format!(
            "forked {SOURCE} through #2 00000002 (claude, cold); next: ccm session send {id} ...\n"
        )
    );
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(env.path("config/session-meta.json")).unwrap())
            .unwrap();
    assert_eq!(meta["sessions"][id]["alias"], "retry");
    let read = env.run(&["session", "read", id]);
    assert!(
        stdout(&read).contains("first") && !stdout(&read).contains("two"),
        "{}",
        stdout(&read)
    );

    let sent = env.run(&["session", "send", id, "go on"]);
    assert_eq!(sent.status.code(), Some(0), "{}", stderr(&sent));
    let waited = env.run(&["session", "wait", id]);
    assert_eq!(
        waited.status.code(),
        Some(0),
        "{}{}",
        stdout(&waited),
        stderr(&waited)
    );
}

#[test]
fn json_and_stderr_both_say_what_the_copy_repaired() {
    let env = Env::sandboxed();
    source(&env);
    let repair = "closed_trailing_tool_use: toolu_1";
    let out = env.run(&["session", "fork", SOURCE, "--at", "4", "--json"]);
    let value: serde_json::Value = serde_json::from_str(stdout(&out).trim()).unwrap();
    let id = value["session"].as_str().unwrap();
    let want = serde_json::json!({
        "type": "forked", "session": id, "from": SOURCE, "provider": "claude", "turn": 4, "turn_id": "00000004", "repairs": [repair],
    });
    assert_eq!(value, want);
    assert_eq!(stderr(&out), "", "a caller parsing it reads one place");
    let out = env.run(&["session", "fork", SOURCE, "--at", "4"]);
    assert!(
        stderr(&out).ends_with(&format!("...\nwarning: {repair}\n")),
        "{}",
        stderr(&out)
    );

    let (code, refused) = env.json(&["session", "fork", SOURCE, "--before", "1"]);
    assert!(
        matches!(&refused, Response::Error { message, code: 1 } if message.contains("ccm session spawn")),
        "{refused:?}"
    );
    assert_eq!(code, 1);
}

#[test]
fn a_fork_is_the_calling_sessions_unless_told_otherwise() {
    let env = Env::sandboxed();
    source(&env);
    let fork = |extra: &[&str]| {
        let mut command = env.ccm(&[&["session", "fork", SOURCE], extra].concat());
        let out = command
            .env("CLAUDE_CODE_SESSION_ID", "caller")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        parent_of(&env, stdout(&out).trim())
    };
    assert_eq!(fork(&[]).as_deref(), Some("caller"));
    assert_eq!(fork(&["--parent", "aaaaaaaa"]).as_deref(), Some(SOURCE));
    assert_eq!(fork(&["--no-parent"]), None);
}

#[test]
fn a_blank_name_is_refused_before_anything_is_made() {
    let env = Env::sandboxed();
    source(&env);
    for name in ["", "  "] {
        let out = env.run(&["session", "fork", SOURCE, "--name", name]);
        assert_eq!(out.status.code(), Some(1));
        assert!(stderr(&out).contains("--name is blank"), "{}", stderr(&out));
    }
    assert!(!env.path("run").exists(), "no daemon was started for it");
    assert_eq!(
        std::fs::read_dir(env.path("claude/projects/-work"))
            .unwrap()
            .count(),
        1
    );
}
