use serde_json::json;

use super::*;
use crate::session::reader::DocKind;
use crate::store::agy::testkit::{temp_root, Fixture};

fn write_lines(lines: &[serde_json::Value]) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("ccm-stats-{}.jsonl", uuid::Uuid::new_v4()));
    std::fs::write(&path, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    path
}

#[test]
fn a_claude_agent_is_counted_from_its_lines_with_each_message_s_usage_once() {
    let usage = json!({ "input_tokens": 10, "output_tokens": 100, "cache_creation_input_tokens": 5, "cache_read_input_tokens": 1000 });
    let assistant = |ts: &str, id: &str, model: &str, content: serde_json::Value| {
        json!({ "type": "assistant", "timestamp": ts, "message": { "id": id, "model": model, "usage": usage, "content": content } })
    };
    let user = |ts: &str, content: serde_json::Value| json!({ "type": "user", "timestamp": ts, "message": { "role": "user", "content": content } });
    let lines = [
        user("2026-03-01T10:00:00Z", json!("Review the diff")),
        json!({ "type": "user", "isMeta": true, "timestamp": "2026-03-01T10:00:01Z", "message": { "content": "<caveat>" } }),
        json!({ "type": "assistant", "timestamp": "2026-03-01T10:00:02Z", "message": { "id": "m1", "model": "claude-a",
                "usage": { "input_tokens": 10, "output_tokens": 3 }, "content": [{ "type": "thinking", "thinking": "hm" }] } }),
        assistant("2026-03-01T10:00:03Z", "m1", "claude-a", json!([{ "type": "tool_use", "id": "t1", "name": "Bash", "input": {} }])),
        assistant("2026-03-01T10:00:03Z", "m1", "claude-a", json!([{ "type": "tool_use", "id": "t2", "name": "Read", "input": {} }])),
        user("2026-03-01T10:00:04Z", json!([{ "type": "tool_result", "tool_use_id": "t1", "content": "boom", "is_error": true }])),
        user("2026-03-01T10:00:05Z", json!([{ "type": "tool_result", "tool_use_id": "t2", "content": [{ "type": "text", "text": "ok" }] }])),
        json!({ "type": "attachment", "timestamp": "2026-03-01T10:00:05Z", "attachment": { "type": "queued_command" } }),
        assistant("2026-03-01T10:00:06Z", "m2", "<synthetic>", json!([{ "type": "text", "text": "Done." }])),
        json!({ "type": "system", "timestamp": "2026-03-01T11:00:00Z", "content": "not a turn" }),
        user("2026-03-01T10:01:00Z", json!([{ "type": "text", "text": "and the tests?" }])),
        assistant("2026-03-01T10:02:00Z", "m3", "claude-b", json!([{ "type": "text", "text": "Pass." }])),
    ];
    let path = write_lines(&lines);
    std::fs::write(&path, format!("{}{{ not json\n", std::fs::read_to_string(&path).unwrap())).unwrap();
    let s = of(&path).unwrap();
    std::fs::remove_file(&path).ok();
    assert_eq!((s.turns, s.calls, s.failed), (4, 2, 1), "two prompts and their replies; a meta line or a notice between replies is no turn");
    assert_eq!(s.models, ["claude-a", "claude-b"], "a synthetic message names no model");
    assert_eq!(s.tokens, [Some(30), Some(300), Some(15), Some(3000)], "three messages, each counted once at its whole usage, not a streaming line's");
    assert_eq!(s.total_tokens(), Some(345));
    assert_eq!(s.duration_ms, Some(120_000), "from the first line to the last of the conversation");
    assert!(claude(Path::new("/nonexistent/agent-a1.jsonl")).is_err());
}

#[test]
fn a_call_the_user_declined_or_interrupted_is_no_failure() {
    let result = |id: &str, content: serde_json::Value| {
        json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "content": content, "is_error": true }] } })
    };
    let calls: Vec<_> = ["t1", "t2", "t3", "t4"].iter().map(|id| json!({ "type": "tool_use", "id": id, "name": "Bash", "input": {} })).collect();
    let path = write_lines(&[
        json!({ "type": "assistant", "message": { "id": "m1", "content": calls } }),
        result("t1", json!("The user doesn't want to proceed with this tool use. The tool use was rejected.")),
        result("t2", json!([{ "type": "image", "source": { "data": "…" } }, { "type": "text", "text": "[Request interrupted by user for tool use]" }])),
        result("t3", json!("Exit code 1\nThe user doesn't want to proceed with this tool use")),
        result("t4", json!([{ "type": "text", "text": "boom" }, 7])),
    ]);
    let s = claude(&path).unwrap();
    std::fs::remove_file(&path).ok();
    assert_eq!((s.calls, s.failed), (4, 2), "a rejection is the result's opening sentence, in a string or its first text part");

    let root = temp_root("stats");
    let files = Fixture::new(&root, uuid::Uuid::new_v4(), "/work")
        .user("clean up")
        .planner("", &[("run_command", json!({ "CommandLine": "rm -rf build" }))])
        .declined_result("rm -rf build")
        .planner("", &[("run_command", json!({ "CommandLine": "make" }))])
        .failed_result("exit 2")
        .planner("", &[("run_command", json!({ "CommandLine": "make test" }))])
        .canceled_result()
        .user("again")
        .planner("Done.", &[])
        .write();
    let s = of(&files.db).unwrap();
    std::fs::remove_dir_all(&root).ok();
    assert_eq!((s.turns, s.calls, s.failed), (4, 3, 1), "a call declined at agy's permission prompt or canceled is no failure; turns are prompts and reply runs");
}

#[test]
fn a_child_s_model_is_the_transcript_s_and_its_state_how_the_transcript_ends() {
    let reply = |stop: &str| json!({ "type": "assistant", "message": { "id": "m1", "model": "claude-opus-5", "stop_reason": stop, "content": [{ "type": "text", "text": "x" }] } });
    let prompt = json!({ "type": "user", "message": { "content": "go" } });
    let ended = json!({ "type": "user", "toolEndsTurn": true, "message": { "content": [{ "type": "tool_result", "tool_use_id": "t", "content": "ok" }] } });
    let mut child = Child::new("a1".to_string(), DocKind::Subagent, std::path::PathBuf::new());
    child.meta.insert("model".to_string(), json!("opus"));
    for (lines, state) in [(vec![prompt.clone(), reply("end_turn")], "done"), (vec![prompt.clone(), reply("tool_use")], "unfinished"), (vec![prompt.clone(), reply("tool_use"), ended], "done")] {
        let path = write_lines(&lines);
        let s = claude(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!((child.model(Some(&s)).as_deref(), child.state(Some(&s)).as_deref()), (Some("claude-opus-5"), Some(state)));
    }
    assert_eq!((child.model(None).as_deref(), child.state(None)), (Some("opus"), None), "with no transcript, the alias its meta asked for");
    child.meta.insert("state".to_string(), json!("failed"));
    assert_eq!(child.state(Some(&Stats { ended: Some(true), ..Stats::default() })).as_deref(), Some("failed"), "a run record's state wins");
}
