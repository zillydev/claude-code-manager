//! The six sanitized fixtures under `testdata/codex/`, each a Codex root cut from real or captured rollouts.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::testkit::{fixture, Root};
use super::*;
use crate::session::reader::about::Kin;
use crate::session::reader::{address, tree};
use crate::session::reader::family::Family;
use crate::session::reader::{DocKind, Kind, Op, Part};
use crate::store::paths::{self, Roots};
use crate::store::recorded::Usage;
use crate::store::Provider;

const SPAWN_PARENT: &str = "01a24d63-5351-7683-ad12-4da816810fc5";
const SPAWN_CHILD: &str = "01a24d63-694b-70e1-bf18-58f3b284b54e";
const RESUMED: &str = "01a24d62-881b-7c73-9b4a-04823550e761";

fn root(name: &str) -> PathBuf {
    fixture(name)
}

/// The fixture's rollout whose id starts with `prefix`.
fn rollout(fixture: &str, prefix: &str) -> PathBuf {
    index(&root(fixture)).rollouts.into_iter().find(|r| r.id.starts_with(prefix)).unwrap_or_else(|| panic!("no {prefix} in {fixture}")).path
}

fn roots(fixture: &str) -> Roots {
    Roots { codex: Some(root(fixture)), ..Roots::default() }
}

/// The last `thread_token_usage` in the rollout: Codex's own running total for the thread.
fn thread_total(path: &Path) -> Usage {
    let text = std::fs::read_to_string(path).unwrap();
    let last = text.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|v| v["type"] == "token_usage_record").unwrap();
    let t = &last["payload"]["thread_token_usage"];
    let n = |k: &str| t[k].as_u64().unwrap();
    Usage { input: n("input_tokens"), cached: n("cached_input_tokens"), output: n("output_tokens"), cache_write: n("cache_write_input_tokens") }
}

fn summed(r: &Reading) -> Usage {
    let mut sum = Usage::default();
    for u in r.turns.iter().filter_map(|t| t.record.usage) {
        sum.input += u.input;
        sum.cached += u.cached;
        sum.output += u.output;
        sum.cache_write += u.cache_write;
    }
    sum
}

fn calls(r: &Reading) -> Vec<(String, bool)> {
    r.doc.model_calls().map(|c| (c.name.clone(), c.result.as_ref().is_some_and(|r| r.is_error))).collect()
}

#[test]
fn every_usage_is_counted_once_so_the_sum_is_codex_s_own_thread_total() {
    for fixture in ["commands", "mixed", "resume", "spawn", "interrupt"] {
        for r in index(&root(fixture)).rollouts {
            let read = read(&r.path).unwrap();
            assert_eq!(summed(&read), thread_total(&r.path), "{fixture}: {}", r.id);
        }
    }
}

#[test]
fn a_fork_counts_its_own_responses_while_its_thread_total_starts_from_its_parent_s() {
    let fork = read(&rollout("fork", "01a24d62-e411")).unwrap();
    let parent = read(&rollout("fork", "01a24d62-881b")).unwrap();
    let total = thread_total(&fork.doc.path);
    assert_eq!(summed(&fork).input + summed(&parent).input, total.input);
    assert_eq!(summed(&fork).output + summed(&parent).output, total.output);
    assert_eq!(fork.meta.forked_from.as_deref(), Some(RESUMED));
    let kinds: Vec<Kind> = fork.doc.turns.iter().map(|t| t.kind).collect();
    assert_eq!(kinds, [Kind::User, Kind::Assistant], "none of the parent's turns are copied in");
    assert_eq!(fork.doc.forked_from.as_deref(), Some(RESUMED));
}

#[test]
fn the_head_alone_says_whether_a_rollout_is_a_fork() {
    let head = |prefix: &str| head_meta(&rollout("fork", prefix)).unwrap_or_else(|| panic!("{prefix}: no session_meta"));
    assert_eq!(head("01a24d62-e411").forked_from.as_deref(), Some(RESUMED));
    assert_eq!(head("01a24d62-881b").forked_from, None);
    let root = Root::of(&[]);
    let unwritten = root.dir.join("rollout-2026-12-11T00-00-00-01a24d62-881b-7c73-9b4a-04823550e761.jsonl");
    std::fs::write(&unwritten, "").unwrap();
    assert_eq!(head_meta(&unwritten), None, "Codex has not written its first line yet");
}

#[test]
fn one_exec_s_commands_are_its_calls_and_the_script_and_its_wait_are_not() {
    let r = read(&rollout("commands", "01a24c05")).unwrap();
    assert_eq!(r.doc.provider, Provider::Codex);
    assert_eq!(r.doc.title, "Review fake-code removal", "the name in session_index.jsonl");
    assert_eq!(r.doc.turns.iter().map(|t| t.kind).collect::<Vec<_>>(), [Kind::User, Kind::Assistant]);
    assert_eq!(calls(&r), [
        ("exec_command".to_string(), false),
        ("exec_command".to_string(), true),
        ("exec_command".to_string(), false),
        ("exec_command".to_string(), false),
    ]);
    let reply = &r.doc.turns[1];
    assert!(reply.uuids[0].starts_with("01a24c05-e7e5"), "an assistant turn is named by Codex's turn id");
    let failed = reply.calls().nth(1).unwrap();
    assert_eq!(r.calls[&failed.id].exit_code, Some(2));
    assert!(failed.input["cmd"].as_str().unwrap().starts_with("rg -n"), "the zsh -lc string");
    assert!(reply.parts.iter().any(|p| matches!(p, Part::Note(n) if n.contains("Rerunning chat test cases"))), "a reasoning summary is a note");
    let last = reply.calls().last().unwrap();
    assert!(last.input["cmd"].as_str().unwrap().starts_with("scripts/test-lock.sh"), "the command completing after its script's output");
    assert_eq!((r.turns[1].record.model.as_deref(), r.turns[1].record.effort.as_deref()), (Some("gpt-6.2-sol"), Some("xhigh")));
    assert_eq!(r.doc.git_branch.as_deref(), Some("main"));
    assert_eq!(r.completions.len(), 1);
    assert_eq!(r.ended, Some(true));
}

#[test]
fn a_patch_an_image_view_and_a_web_search_are_calls_and_a_prompt_s_image_is_a_part() {
    let r = read(&rollout("mixed", "01a24b03")).unwrap();
    let names: Vec<(String, Option<Op>)> = r.doc.model_calls().map(|c| (c.name.clone(), c.op())).collect();
    assert_eq!(names, [
        ("exec_command".to_string(), Some(Op::Shell)),
        ("web__run".to_string(), None),
        ("exec_command".to_string(), Some(Op::Shell)),
        ("view_image".to_string(), Some(Op::Read)),
        ("apply_patch".to_string(), Some(Op::Edit)),
    ]);
    let search = r.doc.model_calls().nth(1).unwrap();
    assert!(search.input["query"].as_str().is_some_and(|q| !q.is_empty()) && !search.result.as_ref().unwrap().text.is_empty());
    let view = r.doc.model_calls().nth(3).unwrap();
    assert!(view.input["path"].as_str().unwrap().starts_with("/Users/dev/"), "the file:// URL as a path");
    assert_eq!(view.result.as_ref().map(|r| (r.text.as_str(), r.images)), Some(("", 1)));
    let patch = r.doc.model_calls().nth(4).unwrap();
    assert_eq!(patch.input["kind"], "update");
    assert!(patch.result.as_ref().unwrap().text.starts_with("Success. Updated the following files"));
    assert!(r.doc.turns[0].parts.iter().any(|p| matches!(p, Part::Image)), "the prompt attached an image");
    assert_eq!(r.turns[1].record.effort, None, "the first turn recorded no effort");
    assert_eq!(r.turns[3].record.effort.as_deref(), Some("xhigh"));
    assert_eq!(r.doc.git_branch, None, "no Git metadata");
    assert!(r.doc.title.starts_with("[Image #1]"), "no index entry: the first prompt's first line: {}", r.doc.title);
}

#[test]
fn a_resume_appends_a_turn_under_the_one_header_and_an_exec_session_is_titled_by_its_prompt() {
    let r = read(&rollout("resume", "01a24d62")).unwrap();
    assert_eq!(r.doc.turns.iter().map(|t| t.kind).collect::<Vec<_>>(), [Kind::User, Kind::Assistant, Kind::User, Kind::Assistant]);
    assert_eq!(r.doc.title, "Run the shell command `echo alpha` once, then reply with exactly: base done");
    assert_eq!(r.doc.turns[3].prose(), "resume done");
    assert_eq!(r.completions.len(), 2);
}

#[test]
fn a_stopped_turn_is_interrupted_its_killed_command_failed_with_minus_one_and_it_has_no_duration() {
    let r = read(&rollout("interrupt", "01a24d64")).unwrap();
    assert_eq!(r.turns.iter().map(|t| t.record.interrupted).collect::<Vec<_>>(), [false, true]);
    let killed = r.doc.model_calls().next().unwrap();
    assert!(killed.result.as_ref().unwrap().is_error);
    assert_eq!(r.calls[&killed.id].exit_code, Some(-1));
    assert!(r.completions.is_empty());
    assert_eq!(r.ended, Some(false));
}

#[test]
fn a_spawned_agent_is_a_child_named_by_its_task_and_linked_to_the_call_that_spawned_it() {
    let parent = read(&rollout("spawn", SPAWN_PARENT)).unwrap();
    let spawn = parent.doc.model_calls().next().unwrap();
    assert_eq!((spawn.name.as_str(), spawn.input.clone()), ("spawn_agent", serde_json::json!({ "task_name": "child" })));
    assert_eq!(spawn.result.as_ref().unwrap().text, "child", "the child's final answer, not the call's output");
    let names: Vec<&str> = parent.doc.model_calls().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["spawn_agent", "wait_agent"]);

    let family = Family::of(&parent.doc);
    assert_eq!(family.children.len(), 1);
    let child = &family.children[0];
    assert_eq!((child.id.as_str(), child.short.as_str(), child.kind), (SPAWN_CHILD, "child", DocKind::Subagent));
    assert_eq!(child.tool_use_id.as_deref(), Some(spawn.id.as_str()));
    assert_eq!(family.spawn_in(child, &parent.doc).as_deref(), Some("#2.1"));
    assert_eq!(index(&root("spawn")).sessions().map(|r| r.id.as_str()).collect::<Vec<_>>(), [SPAWN_PARENT], "the child is no session");
}

#[test]
fn an_agent_reads_from_its_own_history_with_its_task_encrypted() {
    let r = read(&rollout("spawn", SPAWN_CHILD)).unwrap();
    let turns: Vec<(Kind, String)> = r.doc.turns.iter().map(|t| (t.kind, t.prose())).collect();
    assert_eq!(turns, [
        (Kind::User, "[task from /root · text encrypted on disk]".to_string()),
        (Kind::Assistant, "I’ll run the command once.\nchild".to_string()),
    ]);
    assert_eq!(calls(&r), [("exec_command".to_string(), false)], "the copied spawn_agent call is its spawner's");
    assert_eq!(r.meta.agent.as_ref().map(|a| (a.name(), a.parent.as_str())), Some(("child", SPAWN_PARENT)));
    assert_eq!(r.meta.forked_from, None, "an agent's fork link is its spawner");
    assert_eq!(r.ended, Some(true));
}

#[test]
fn a_child_opens_by_scoped_address_by_id_prefix_or_by_path_and_a_shared_prefix_names_the_session() {
    let roots = roots("spawn");
    let by_addr = address::open(&roots, "01a24d63/child").unwrap();
    assert_eq!((by_addr.name.as_str(), by_addr.doc.origin.kind), ("01a24d63/child", DocKind::Subagent));
    assert_eq!(by_addr.doc.title, "child");
    assert_eq!(address::open(&roots, "01a24d63-69").unwrap().name, "01a24d63/child");
    assert_eq!(address::open(&roots, rollout("spawn", SPAWN_CHILD).to_str().unwrap()).unwrap().name, "01a24d63/child");
    // The parent and its agent share 8 characters; only sessions are matched first.
    let session = address::open(&roots, "01a24d63").unwrap();
    assert_eq!((session.name.as_str(), session.doc.session_id.as_str()), ("01a24d63", SPAWN_PARENT));
    assert_eq!(paths::resolve_session(&roots, "01a24d63").unwrap().1, "01a24d63");
}

#[test]
fn two_agents_given_one_task_name_each_get_a_handle_of_their_own() {
    let root = Root::of(&["spawn"]);
    let twin = "01a24d63-6aaa-70e1-bf18-58f3b284b54e";
    root.copy_as(SPAWN_CHILD, twin);
    let roots = Roots { codex: Some(root.dir.clone()), ..Roots::default() };
    let parent = address::open(&roots, "01a24d63").unwrap();
    let family = Family::of(&parent.doc);
    let mut shorts: Vec<&str> = family.children.iter().map(|c| c.short.as_str()).collect();
    shorts.sort();
    assert_eq!(shorts, ["child~01a24d63-69", "child~01a24d63-6a"]);
    assert_eq!(address::open(&roots, "01a24d63/child~01a24d63-6a").unwrap().doc.session_id, twin);
    let err = address::open(&roots, "01a24d63/child").unwrap_err().to_string();
    assert!(err.contains("matches 2 children"), "{err}");
}

/// The spawn fixture with a second session whose id shares the parent's first 10 characters.
fn crowded() -> (Root, Roots) {
    let root = Root::of(&["spawn"]);
    root.copy_as(SPAWN_PARENT, "01a24d63-5aaa-7683-ad12-4da816810fc5");
    let roots = Roots { codex: Some(root.dir.clone()), ..Roots::default() };
    (root, roots)
}

#[test]
fn a_prefix_two_sessions_share_is_ambiguous_and_never_opens_an_agent_that_also_has_it() {
    let (_root, roots) = crowded();
    // The child 01a24d63-694b starts with these too; the sessions' ambiguity stands.
    for prefix in ["01a24d63", "01a24d63-5"] {
        let err = address::open(&roots, prefix).unwrap_err().to_string();
        assert!(err.contains("matches 2 sessions"), "{prefix}: {err}");
    }
    assert_eq!(address::open(&roots, "01a24d63-69").unwrap().name, "01a24d63-53/child", "an agent's own prefix still opens it");
}

#[test]
fn tree_names_children_under_the_session_s_unique_short_id_so_its_links_open() {
    let (_root, roots) = crowded();
    let opened = address::open(&roots, SPAWN_PARENT).unwrap();
    assert_eq!(opened.name, "01a24d63-53");
    let kin = Kin::new(&opened.doc, None);
    let tree = tree::build(&opened.doc, &kin, &opened.name);
    let child = &tree.subagents[0];
    assert_eq!((child.addr.as_str(), child.spawn.as_deref()), ("01a24d63-53/child", Some("#2.1")));
    assert_eq!(address::open(&roots, &child.addr).unwrap().doc.session_id, SPAWN_CHILD, "the printed address opens");
}

#[test]
fn an_agent_s_agent_is_addressed_under_it_and_shares_a_task_name_without_colliding() {
    let root = Root::of(&["spawn"]);
    let grand = "01a24d63-7777-7000-8000-000000000002";
    root.spawn(SPAWN_CHILD, grand, "/root/child/child");
    let roots = Roots { codex: Some(root.dir.clone()), ..Roots::default() };
    let parent = address::open(&roots, "01a24d63").unwrap();
    let family = Family::of(&parent.doc);
    let mut shorts: Vec<(&str, Option<&str>)> = family.children.iter().map(|c| (c.short.as_str(), c.parent_agent.as_deref())).collect();
    shorts.sort();
    assert_eq!(shorts, [("child", None), ("child/child", Some(SPAWN_CHILD))]);
    assert_eq!(address::open(&roots, "01a24d63/child").unwrap().doc.session_id, SPAWN_CHILD, "one segment names the direct child");
    let nested = address::open(&roots, "01a24d63/child/child").unwrap();
    assert_eq!((nested.doc.session_id.as_str(), nested.name.as_str()), (grand, "01a24d63/child/child"));
    let kin = Kin::new(&parent.doc, None);
    let tree = tree::build(&parent.doc, &kin, &parent.name);
    let under = &tree.subagents[0].children;
    assert_eq!(under.iter().map(|a| (a.addr.as_str(), a.spawn.as_deref())).collect::<Vec<_>>(), [("01a24d63/child/child", Some("#2.2"))]);
}

#[test]
fn an_agent_whose_head_is_cut_inside_a_character_is_still_an_agent() {
    let root = Root::of(&["spawn"]);
    let child = root.rollout(SPAWN_CHILD);
    let id = "01a24d63-8888-70e1-bf18-58f3b284b54e";
    // Laid out as Codex writes a spawned agent's first line, its instructions running past the 16 KiB head.
    let mut first = format!(
        r#"{{"timestamp":"2026-12-06T22:04:50.381Z","ordinal":0,"type":"session_meta","payload":{{"id":"{id}","parent_thread_id":"{SPAWN_PARENT}","thread_source":"subagent","agent_path":"/root/wide","base_instructions":""#
    );
    // Pad so the 16 KiB cut falls on the second byte of a two-byte character.
    if (16 * 1024 - first.len()) % 2 == 0 {
        first.push('a');
    }
    first.push_str(&"é".repeat(9_000));
    first.push_str(r#""}}"#);
    assert!(!first.is_char_boundary(16 * 1024), "the cut must land inside a character");
    std::fs::write(child.with_file_name(format!("rollout-2026-12-07T03-35-01-{id}.jsonl")), first + "\n").unwrap();
    let wide = index(&root.dir).rollouts.into_iter().find(|r| r.id == id).unwrap();
    assert_eq!(wide.parent.as_deref(), Some(SPAWN_PARENT));
    assert!(!index(&root.dir).sessions().any(|r| r.id == id), "an agent is no session");
}

#[test]
fn a_rollout_names_its_id_and_root_and_a_half_written_line_is_left_for_later() {
    let path = rollout("resume", RESUMED);
    assert_eq!(rollout_id(&path).map(|u| u.to_string()).as_deref(), Some(RESUMED));
    assert_eq!(root_of(&path), Some(root("resume")));
    assert_eq!(rollout_id(Path::new("/r/rollout-x.jsonl")), None);
    assert_eq!(root_of(Path::new("/tmp/rollout-2026-12-07T03-33-53-01a24d62-881b-7c73-9b4a-04823550e761.jsonl")), None);

    let tmp = Root::of(&["resume"]);
    let copy = tmp.rollout(RESUMED);
    let mut text = std::fs::read_to_string(&copy).unwrap();
    text.push_str(r#"{"timestamp":"2026-12-06T22:05:00.000Z","ordinal":99,"type":"event_msg","payload":{"type":"item_compl"#);
    std::fs::write(&copy, text).unwrap();
    assert_eq!(read(&copy).unwrap().doc.turns.len(), 4);
}

/// An MCP tool a script called through `exec` (codex 0.175.0) is on disk only as its `McpToolCall` item, so it is a call
/// named and carried by that item's id; a model's own raw call of the same id draws once.
#[test]
fn an_mcp_tool_call_is_a_call_carrying_its_item_id_and_a_raw_call_of_that_id_draws_once() {
    let line = |n: u32, kind: &str, payload: &str| {
        format!(r#"{{"timestamp":"2026-12-10T10:00:{n:02}.000Z","ordinal":{n},"type":"{kind}","payload":{payload}}}"#)
    };
    let turn = r#""turn_id":"01a25f75-32d5-7762-b304-72cf96946505""#;
    let item = |id: &str| {
        format!(
            r#"{{"type":"item_completed",{turn},"item":{{"type":"McpToolCall","id":"{id}","server":"echo","tool":"shout","arguments":{{"text":"hello"}},"status":"completed","result":{{"content":[{{"type":"text","text":"HELLO"}}]}},"error":null}}}}"#
        )
    };
    let lines = [
        line(0, "session_meta", r#"{"id":"01a25f75-32be-7711-876b-9482da13a829","cwd":"/w","cli_version":"0.175.0","originator":"t"}"#),
        line(1, "event_msg", &format!(r#"{{"type":"task_started",{turn}}}"#)),
        line(2, "event_msg", &format!(r#"{{"type":"item_completed",{turn},"item":{{"type":"UserMessage","id":"01a25f75-u","content":[{{"type":"text","text":"shout"}}]}}}}"#)),
        line(3, "response_item", r#"{"type":"custom_tool_call","call_id":"call_script","name":"exec","input":"text(await tools.mcp__echo__shout({text:\"hello\"}))"}"#),
        line(4, "event_msg", &item("exec-cdd8d465")),
        line(5, "response_item", r#"{"type":"custom_tool_call_output","call_id":"call_script","output":"HELLO"}"#),
        line(6, "response_item", r#"{"type":"function_call","call_id":"call_direct","name":"mcp__echo__shout","arguments":"{\"text\":\"hello\"}"}"#),
        line(7, "event_msg", &item("call_direct")),
        line(8, "response_item", r#"{"type":"function_call_output","call_id":"call_direct","output":"HELLO"}"#),
        line(9, "event_msg", &format!(r#"{{"type":"task_complete",{turn}}}"#)),
    ];
    let tmp = Root::of(&[]);
    let day = tmp.dir.join("sessions/2026/12/10");
    std::fs::create_dir_all(&day).unwrap();
    let path = day.join("rollout-2026-12-10T10-00-00-01a25f75-32be-7711-876b-9482da13a829.jsonl");
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    let r = read(&path).unwrap();
    let mcp: Vec<(&str, &str)> = r.doc.model_calls().map(|c| (c.id.as_str(), c.name.as_str())).collect();
    assert_eq!(mcp, [("exec-cdd8d465", "mcp__echo__shout"), ("call_direct", "mcp__echo__shout")]);
    let first = r.doc.model_calls().next().unwrap();
    assert_eq!((first.input["text"].as_str(), first.result.as_ref().map(|r| r.text.as_str())), (Some("hello"), Some("HELLO")));
    let reply = r.doc.turns.iter().position(|t| t.kind == Kind::Assistant).unwrap();
    assert!(r.turns[reply].items.iter().any(|id| id == "exec-cdd8d465"), "the turn carries the item's id: {:?}", r.turns[reply].items);
}

/// The `commands` rollout with each usage record passed through `edit` and one all-zero record appended after the last.
fn with_zero_usage(tmp: &Root, edit: impl Fn(&mut Value)) -> Reading {
    let path = tmp.rollout("01a24c05-d534");
    let mut lines: Vec<Value> = std::fs::read_to_string(&path).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    lines.iter_mut().filter(|v| v["type"] == "token_usage_record").for_each(&edit);
    let last = lines.iter().rposition(|v| v["type"] == "token_usage_record").unwrap();
    let mut zero = lines[last].clone();
    zero["payload"]["response_id"] = "resp_zero".into();
    zero["payload"]["usage"] = serde_json::json!({ "input_tokens": 0, "cached_input_tokens": 0, "cache_write_input_tokens": 0, "output_tokens": 0 });
    lines.insert(last + 1, zero);
    std::fs::write(&path, lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n") + "\n").unwrap();
    read(&path).unwrap()
}

#[test]
fn an_all_zero_usage_record_keeps_the_last_context_size() {
    let tmp = Root::of(&["commands"]);
    let r = with_zero_usage(&tmp, |_| {});
    assert_eq!(r.context, 103354, "the last record that measured an input");
    let reply = r.turns.iter().rfind(|t| t.record.usage.is_some()).unwrap();
    assert_eq!(reply.context, Some(103354));

    let tmp = Root::of(&["commands"]);
    let r = with_zero_usage(&tmp, |v| v["payload"]["usage"]["input_tokens"] = 0.into());
    assert_eq!(r.context, 0, "no record ever measured an input");
}

#[test]
fn codex_tool_calls_attribute_usage_deltas_between_responses() {
    let line = |ord: u64, kind: &str, payload: &str| {
        format!(r#"{{"timestamp":"2026-12-10T10:00:{ord:02}Z","ordinal":{ord},"type":"{kind}","payload":{payload}}}"#)
    };
    let turn = r#""turn_id":"turn_tok""#;
    let lines = [
        line(0, "session_meta", r#"{"id":"01a25f75-32be-7711-876b-9482da13a830","cwd":"/w","cli_version":"0.175.0","originator":"t"}"#),
        line(1, "event_msg", &format!(r#"{{"type":"task_started",{turn}}}"#)),
        line(2, "event_msg", &format!(r#"{{"type":"item_completed",{turn},"item":{{"type":"UserMessage","id":"u1","content":[{{"type":"text","text":"run"}}]}}}}"#)),
        line(3, "token_usage_record", &format!(r#"{{{turn},"response_id":"r1","usage":{{"input_tokens":15000,"cached_input_tokens":0,"output_tokens":50}}}}"#)),
        line(4, "event_msg", &format!(r#"{{"type":"item_completed",{turn},"item":{{"type":"CommandExecution","id":"cmd_1","command":["/bin/zsh","-lc","ls"],"cwd":"/w","status":"completed","aggregated_output":"lots of output","exit_code":0}}}}"#)),
        line(5, "token_usage_record", &format!(r#"{{{turn},"response_id":"r2","usage":{{"input_tokens":24723,"cached_input_tokens":15000,"output_tokens":40}}}}"#)),
        line(6, "event_msg", &format!(r#"{{"type":"task_complete",{turn}}}"#)),
    ];
    let tmp = Root::of(&[]);
    let day = tmp.dir.join("sessions/2026/12/10");
    std::fs::create_dir_all(&day).unwrap();
    let path = day.join("rollout-2026-12-10T10-00-00-01a25f75-32be-7711-876b-9482da13a830.jsonl");
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    let rendered = super::transcript::open(&path, "w".into(), false).unwrap();
    let crate::session::render::RenderedTurn::Assistant { blocks, .. } = &rendered.turns[1] else { panic!() };
    let crate::session::render::RenderedBlock::ToolCall { context_tokens, .. } = &blocks[0] else { panic!() };
    assert_eq!(*context_tokens, Some(crate::session::render::ToolTokens { tokens: 9_723, exact: true }));
}

#[test]
fn codex_assistant_turn_preserves_per_block_timestamps() {
    let line = |ts: &str, ord: u64, kind: &str, payload: &str| {
        format!(r#"{{"timestamp":"{ts}","ordinal":{ord},"type":"{kind}","payload":{payload}}}"#)
    };
    let turn = r#""turn_id":"turn_ts""#;
    let lines = [
        line("2026-12-10T10:00:00Z", 0, "session_meta", r#"{"id":"01a25f75-32be-7711-876b-9482da13a831","cwd":"/w","cli_version":"0.175.0","originator":"t"}"#),
        line("2026-12-10T10:00:00Z", 1, "event_msg", &format!(r#"{{"type":"task_started",{turn}}}"#)),
        line("2026-12-10T10:00:00Z", 2, "event_msg", &format!(r#"{{"type":"item_completed",{turn},"item":{{"type":"UserMessage","id":"u1","content":[{{"type":"text","text":"go"}}]}}}}"#)),
        line("2026-12-10T10:00:05Z", 3, "event_msg", &format!(r#"{{"type":"item_completed",{turn},"item":{{"type":"AgentMessage","id":"m1","content":[{{"type":"Text","text":"starting"}}]}}}}"#)),
        line("2026-12-10T10:02:10Z", 4, "event_msg", &format!(r#"{{"type":"item_completed",{turn},"item":{{"type":"CommandExecution","id":"cmd_1","command":["/bin/zsh","-lc","ls"],"cwd":"/w","status":"completed","aggregated_output":"ok","exit_code":0}}}}"#)),
        line("2026-12-10T10:05:30Z", 5, "event_msg", &format!(r#"{{"type":"item_completed",{turn},"item":{{"type":"AgentMessage","id":"m2","content":[{{"type":"Text","text":"finished"}}]}}}}"#)),
        line("2026-12-10T10:05:31Z", 6, "event_msg", &format!(r#"{{"type":"task_complete",{turn}}}"#)),
    ];
    let tmp = Root::of(&[]);
    let day = tmp.dir.join("sessions/2026/12/10");
    std::fs::create_dir_all(&day).unwrap();
    let path = day.join("rollout-2026-12-10T10-00-00-01a25f75-32be-7711-876b-9482da13a831.jsonl");
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    let rendered = super::transcript::open(&path, "w".into(), false).unwrap();
    let crate::session::render::RenderedTurn::Assistant { block_times, .. } = &rendered.turns[1] else { panic!() };
    let iso: Vec<String> = block_times.iter().map(|t| t.unwrap().to_rfc3339()).collect();
    assert_eq!(iso, ["2026-12-10T10:00:05+00:00", "2026-12-10T10:02:10+00:00", "2026-12-10T10:05:30+00:00"]);
}

#[test]
fn image_generation_items_render_saved_inline_and_failed_results() {
    let root = Root::of(&[]);
    let path = root.dir.join("rollout-2026-12-19T00-00-00-01a25f75-32be-7711-876b-9482da13a839.jsonl");
    let saved = root.dir.join("gen.png");
    std::fs::write(&saved, b"\x89PNG\r\n\x1a\nfile-bytes").unwrap();
    let inline_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b"\x89PNG\r\n\x1a\ninline");
    let line = |ord, payload| super::testkit::codex_line(&serde_json::json!("2026-12-19T00:00:00Z"), ord, "event_msg", payload);
    let lines = [
        line(0, serde_json::json!({"type":"task_started","turn_id":"t"})),
        line(1, serde_json::json!({"type":"item_completed","turn_id":"t","item":{
            "type":"ImageGeneration","id":"ig1","status":"completed",
            "revised_prompt":"a small cat","saved_path":saved,"result":""
        }})),
        line(2, serde_json::json!({"type":"item_completed","turn_id":"t","item":{
            "type":"ImageGeneration","id":"ig2","status":"completed",
            "revised_prompt":"inline art","saved_path":null,"result":inline_b64
        }})),
        line(3, serde_json::json!({"type":"item_completed","turn_id":"t","item":{
            "type":"ImageGeneration","id":"ig3","status":"failed",
            "revised_prompt":"too many","saved_path":null,"result":"",
            "failure":{"type":"usageLimitExceeded","limitId":"images","resetsAt":null}
        }})),
    ];
    std::fs::write(&path, lines.join("\n")).unwrap();
    let session = super::transcript::open(&path, "test".into(), true).unwrap();
    let crate::session::render::RenderedTurn::Assistant { blocks, .. } = &session.turns[0] else { panic!("no reply") };
    assert_eq!(blocks.len(), 3);
    let crate::session::render::RenderedBlock::ToolCall { name, input_summary, result: Some(r1), .. } = &blocks[0] else { panic!("missing ig1") };
    assert_eq!((name.as_str(), input_summary.as_str(), r1.is_error, r1.images.len()), ("image_generation", "a small cat", false, 1));
    assert_eq!(r1.images[0].media_type, "image/png");
    let crate::session::render::RenderedBlock::ToolCall { result: Some(r2), .. } = &blocks[1] else { panic!("missing ig2") };
    assert_eq!((r2.is_error, r2.images.len(), r2.images[0].data.as_str()), (false, 1, inline_b64.as_str()));
    let crate::session::render::RenderedBlock::ToolCall { result: Some(r3), .. } = &blocks[2] else { panic!("missing ig3") };
    assert_eq!((r3.is_error, r3.images.len(), r3.text.as_str()), (true, 0, "Image generation usage limit exceeded"));
}

#[test]
fn codex_turn_context_service_tier_sets_assistant_fast_flag() {
    let root = Root::of(&[]);
    let path = root.dir.join("rollout-2026-12-19T00-00-00-01a25f75-32be-7711-876b-9482da13a840.jsonl");
    let line = |ord, kind, payload| super::testkit::codex_line(&serde_json::json!("2026-12-19T00:00:00Z"), ord, kind, payload);
    let lines = [
        line(0, "event_msg", serde_json::json!({"type":"task_started","turn_id":"t1"})),
        line(1, "turn_context", serde_json::json!({"turn_id":"t1","model":"gpt-6.3-astra","effort":"medium","service_tier":"priority"})),
        line(2, "event_msg", serde_json::json!({"type":"item_completed","turn_id":"t1","item":{"type":"AgentMessage","id":"m1","content":[{"type":"Text","text":"fast reply"}]}})),
        line(3, "event_msg", serde_json::json!({"type":"task_complete","turn_id":"t1"})),
        line(4, "event_msg", serde_json::json!({"type":"task_started","turn_id":"t2"})),
        line(5, "turn_context", serde_json::json!({"turn_id":"t2","model":"gpt-6.3-astra","effort":"medium","service_tier":"default"})),
        line(6, "event_msg", serde_json::json!({"type":"item_completed","turn_id":"t2","item":{"type":"AgentMessage","id":"m2","content":[{"type":"Text","text":"standard reply"}]}})),
        line(7, "event_msg", serde_json::json!({"type":"task_complete","turn_id":"t2"})),
    ];
    std::fs::write(&path, lines.join("\n")).unwrap();
    let session = super::transcript::open(&path, "test".into(), false).unwrap();
    let fasts: Vec<Option<bool>> = session
        .turns
        .iter()
        .filter_map(|t| match t {
            crate::session::render::RenderedTurn::Assistant { fast, .. } => Some(*fast),
            _ => None,
        })
        .collect();
    assert_eq!(fasts, [Some(true), Some(false)]);
}

#[test]
fn only_a_thread_named_in_the_index_lists_a_generated_title() {
    let root = testkit::Root::of(&["commands", "mixed"]);
    let generated = || -> Vec<bool> {
        let found = super::discover::discover(&root.dir).unwrap();
        let named = titles(&root.dir);
        assert!(found.sessions.iter().all(|s| s.has_generated_title == named.contains_key(&s.id)));
        found.sessions.iter().map(|s| s.has_generated_title).collect()
    };
    assert!(generated().contains(&true));
    std::fs::write(root.dir.join("session_index.jsonl"), "").unwrap();
    assert!(!generated().contains(&true), "a first prompt is no title");
}

/// Codex repeats what it posts to the user mid-turn as an agent message of the call's id: each is read once, the
/// question as its call (a script's too, which has no raw call) and the message as its text.
#[test]
fn a_posted_question_is_one_call_and_a_posted_message_is_its_text() {
    let root = Root::of(&[]);
    let path = root.dir.join("rollout-2026-12-30T00-00-00-01a2c802-b472-7223-a324-f2a611973418.jsonl");
    let ask = |title: &str| serde_json::json!({ "questions": [{ "title": title, "options": ["Blue", "Green"] }] });
    let raw = |id: &str, name: &str, args: Value| serde_json::json!({ "type": "function_call", "name": name, "arguments": args.to_string(), "call_id": id });
    let output = |id: &str| serde_json::json!({ "type": "function_call_output", "call_id": id, "output": "{\"accepted\":true}" });
    let item = |id: &str, text: &str, questions: Value| {
        let item = serde_json::json!({ "type": "AgentMessage", "id": id, "content": [{ "type": "Text", "text": text }], "delivery": "async", "questions": questions });
        serde_json::json!({ "type": "item_completed", "turn_id": "t1", "item": item })
    };
    let user = |id: &str, text: &str| {
        serde_json::json!({ "type": "item_completed", "turn_id": "t1", "item": { "type": "UserMessage", "id": id, "content": [{ "type": "text", "text": text }] } })
    };
    let lines = [
        ("session_meta", serde_json::json!({ "id": "01a2c802-b472-7223-a324-f2a611973418", "cwd": "/w", "cli_version": "0.180.0", "originator": "t" })),
        ("event_msg", serde_json::json!({ "type": "task_started", "turn_id": "t1" })),
        ("event_msg", user("u1", "go")),
        ("response_item", raw("call_1", ASK_ASYNC, ask("Which color?"))),
        ("event_msg", item("call_1", "Which color?\n- Blue\n- Green", ask("Which color?")["questions"].clone())),
        ("response_item", output("call_1")),
        ("response_item", raw("call_2", MESSAGE_ASYNC, serde_json::json!({ "message": "Half way" }))),
        ("event_msg", item("call_2", "Half way", Value::Null)),
        ("response_item", output("call_2")),
        ("event_msg", item("call_3", "Which size?\n- Blue\n- Green", ask("Which size?")["questions"].clone())),
        ("event_msg", user("u2", "Green")),
        ("event_msg", serde_json::json!({ "type": "task_complete", "turn_id": "t1" })),
    ];
    let lines: Vec<String> = lines.into_iter().enumerate().map(|(n, (kind, p))| super::testkit::codex_line(&serde_json::json!("2026-12-30T00:00:00Z"), n as u64, kind, p)).collect();
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    let reading = read(&path).unwrap();
    let parts: Vec<String> = reading.doc.turns[1]
        .parts
        .iter()
        .map(|p| match p {
            Part::Text(t) => t.clone(),
            Part::Call(c) => format!("{}: {} -> {:?}", c.name, crate::session::reader::call_summary(&c.name, &c.input), c.result.as_ref().map(|r| r.text.as_str())),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(parts, ["request_user_input_async: Which color? -> Some(\"\")", "Half way", "request_user_input_async: Which size? -> Some(\"\")"]);
    assert_eq!(reading.doc.turns[1].calls().map(|c| c.op()).collect::<Vec<_>>(), [Some(Op::Ask), Some(Op::Ask)]);
    let items = &reading.turns[1].items;
    assert!(["call_1", "call_2", "call_3"].iter().all(|id| items.iter().any(|i| i == id)), "the live blocks hand over by these: {items:?}");
}

/// The list's row names the questions no prompt has followed, whether or not the turn that asked them ended.
#[test]
fn a_row_carries_the_questions_asked_since_the_last_prompt() {
    let root = Root::of(&[]);
    let id = "01a2c802-b472-7223-a324-f2a611973418";
    let day = root.dir.join("sessions/2026/12/30");
    std::fs::create_dir_all(&day).unwrap();
    let path = day.join(format!("rollout-2026-12-30T00-00-00-{id}.jsonl"));
    let ask = |call: &str| {
        let title = if call == "blank" { " " } else { "Which?" };
        let args = serde_json::json!({ "questions": [{ "title": title }] }).to_string();
        let receipt = serde_json::json!({ "type": "function_call_output", "call_id": call, "output": "{\"accepted\":true}" });
        [("response_item", serde_json::json!({ "type": "function_call", "name": ASK_ASYNC, "arguments": args, "call_id": call })), ("response_item", receipt)]
    };
    let user = |id: &str| {
        let item = serde_json::json!({ "type": "UserMessage", "id": id, "content": [{ "type": "text", "text": "go" }] });
        [("event_msg", serde_json::json!({ "type": "item_completed", "turn_id": "t1", "item": item }))]
    };
    let start = [
        ("session_meta", serde_json::json!({ "id": id, "cwd": "/w", "cli_version": "0.180.0", "originator": "t", "source": "vscode" })),
        ("event_msg", serde_json::json!({ "type": "task_started", "turn_id": "t1" })),
    ];
    let done = [("event_msg", serde_json::json!({ "type": "task_complete", "turn_id": "t1" }))];
    let open = |lines: Vec<(&str, Value)>| {
        let all = start.iter().cloned().chain(lines).enumerate();
        let text: Vec<String> = all.map(|(n, (kind, p))| super::testkit::codex_line(&serde_json::json!("2026-12-30T00:00:00Z"), n as u64, kind, p)).collect();
        std::fs::write(&path, text.join("\n") + "\n").unwrap();
        let found = discover::discover(&root.dir).unwrap();
        found.sessions.into_iter().find(|s| s.id == id).unwrap_or_else(|| panic!("listed: {:?}", found.warnings)).open_asks
    };
    assert_eq!(open([&user("u1")[..], &ask("old"), &user("u2"), &ask("a"), &ask("blank"), &ask("b")].concat()), ["a", "b"], "mid-turn; a blank one asks nothing");
    assert_eq!(open([&user("u1")[..], &ask("a"), &done].concat()), ["a"], "the turn ended on it");
    assert!(open([&user("u1")[..], &ask("a"), &user("u2"), &done].concat()).is_empty(), "a prompt answered it");
}
