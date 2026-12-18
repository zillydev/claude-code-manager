//! Opening a session maps every rendered turn faithfully: ids, fork cuts, merged and queued prompts, tool results,
//! compaction, and a rewound branch shown read-only and never followed.

use std::sync::Arc;

use ccm_core::store::{OpenCache, Opened, SessionFile, tool_summary};
use ccm_domain::Provider;
use ccm_domain::backend::transcript::{Block, EffortUsage, ModelUsage, ToolResult, Turn, TurnKind, TurnStats};

use claude_code_manager_core::store::agy::testkit::Fixture;
use serde_json::json;

use super::{RICH, RICH_ID, file, line, rows, store, temp, text_reply, u, user, write_session};
use crate::sid;

fn open(branch: Option<&str>) -> Opened {
    let (_tmp, root) = temp();
    write_session(&root, "-work-app", RICH_ID, RICH);
    let store = store(Some(&root), None);
    let rows = rows(&store);
    store.open(&file(&rows, RICH_ID), branch, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("open: {e}"))
}

fn kinds(turns: &[Turn]) -> Vec<&'static str> {
    turns
        .iter()
        .map(|t| match t.kind {
            TurnKind::User { .. } => "user",
            TurnKind::Assistant { .. } => "assistant",
            TurnKind::Command { .. } => "command",
            TurnKind::Bash { .. } => "bash",
            TurnKind::System { .. } => "system",
            TurnKind::TaskNotification { .. } => "task",
            TurnKind::PeerMessage { .. } => "peer",
            TurnKind::ApiError { .. } => "api_error",
            TurnKind::Interrupted => "interrupted",
            TurnKind::Compaction { .. } => "compaction",
        })
        .collect()
}

#[test]
fn the_live_branch_maps_every_turn_with_its_ids() {
    let opened = open(None);
    let t = &opened.transcript;
    assert_eq!((t.session.as_str(), t.provider, t.branch.as_deref()), (RICH_ID, Some(Provider::Claude), None));
    assert_eq!(t.title, "Thanks");
    assert_eq!(kinds(&t.turns), ["user", "assistant", "user", "user", "assistant", "compaction", "bash", "user", "assistant"]);
    assert!(opened.tail.is_some(), "the live branch is followed");

    let first = &t.turns[0];
    assert_eq!((first.uuid.as_str(), first.fork_uuid.as_deref()), (u(1).as_str(), Some(u(1).as_str())));
    assert_eq!(first.at_ms, Some(1_796_032_800_000), "2026-11-30T10:00:00Z");

    // One reply over four lines: thinking, a call answered by a pure result line, then text.
    let reply = &t.turns[1];
    assert_eq!(reply.uuid, u(2));
    assert_eq!(reply.uuids, [u(2), u(3), u(4), u(5)]);
    assert_eq!(reply.message_ids, ["msg_1", "msg_1", "msg_2"]);
    assert_eq!(reply.fork_uuid.as_deref(), Some(u(5).as_str()), "a fork takes the whole reply");
    let TurnKind::Assistant { model, blocks, .. } = &reply.kind else { panic!("{reply:?}") };
    assert_eq!(model.as_deref(), Some("claude-opus-5-5"));
    let [Block::Thinking { summarized: false, .. }, Block::ToolCall { id, name, input_json, summary, result, .. }, Block::Text { text }] =
        blocks.as_slice()
    else {
        panic!("{blocks:?}")
    };
    assert_eq!((id.as_str(), name.as_str(), text.as_str()), ("toolu_1", "Bash", "All 3 tests pass."));
    assert!(input_json.contains("cargo test") && !summary.is_empty(), "{input_json} / {summary}");
    let want = ToolResult::text("toolu_1", "test result: ok. 3 passed", false);
    assert_eq!(result.as_ref(), Some(&want));

    let merged = &t.turns[2];
    assert!(matches!(&merged.kind, TurnKind::User { text, images } if text == "Now lint and test" && images.is_empty()));
    assert_eq!(merged.merged_uuids, [u(0xf1)]);
    let queued = &t.turns[3];
    assert!(matches!(&queued.kind, TurnKind::User { text, .. } if text == "also format"));
    assert_eq!((queued.uuid.as_str(), queued.sent_as.as_deref()), (u(9).as_str(), Some(u(0xf2).as_str())));

    // The divider stands for the summary line Claude kept.
    let compaction = &t.turns[5];
    let TurnKind::Compaction { messages_before, summary } = &compaction.kind else { panic!("{compaction:?}") };
    assert_eq!((*messages_before, summary.as_deref()), (5, Some("Summary: the tests pass and lint is clean.")));
    assert_eq!((compaction.uuid.as_str(), compaction.fork_uuid.as_deref()), (u(12).as_str(), Some(u(12).as_str())));

    let bash = &t.turns[6];
    assert!(
        matches!(&bash.kind, TurnKind::Bash { command, output, stderr: None } if command == "ls" && output.as_deref() == Some("Cargo.toml"))
    );
    assert_eq!(bash.uuids, [u(13), u(14)]);

    // The header counts the active path (from the compaction's boundary on, 10:00:10 to 10:00:15) only, each API
    // message's usage once; input counts the cache reads and writes (5 + 0 + 200).
    let opus = ModelUsage { model: "claude-opus-5-5".into(), lines: 1, efforts: Vec::new() };
    let stats = TurnStats {
        input_tokens: 205,
        output_tokens: 3,
        context_tokens: 205,
        messages: 16,
        cache_write_tokens: 0,
        cache_read_tokens: 200,
        duration_secs: Some(5),
        models: vec![opus],
        cli_version: None,
    };
    assert_eq!(t.stats, stats);
}

#[test]
fn a_rewound_branch_shows_its_own_path_and_is_not_followed() {
    let opened = open(Some(&u(7)));
    let t = &opened.transcript;
    assert_eq!(t.branch.as_deref(), Some(u(7).as_str()));
    assert!(opened.tail.is_none(), "new lines extend the live branch, never this one");
    let texts: Vec<String> = t
        .turns
        .iter()
        .filter_map(|turn| match &turn.kind {
            TurnKind::User { text, .. } => Some(text.clone()),
            TurnKind::Assistant { blocks, .. } => blocks.iter().find_map(|b| match b {
                Block::Text { text } => Some(text.clone()),
                _ => None,
            }),
            _ => None,
        })
        .collect();
    assert!(texts.contains(&"Draft reply".to_owned()), "{texts:?}");
    assert!(!texts.contains(&"Now lint and test".to_owned()), "{texts:?}");
}

#[test]
fn an_unknown_branch_falls_back_to_the_live_one() {
    let opened = open(Some("not-a-uuid"));
    assert_eq!(opened.transcript.branch, None);
    assert!(opened.tail.is_some());
}

#[test]
fn an_agy_session_maps_its_thinking_and_its_checkpoint_divider() {
    let (_tmp, root) = temp();
    let cid = uuid::Uuid::new_v4();
    let mut session = Fixture::new(&root, cid, "/work/app");
    session.user("read it").planner("Done reading.", &[]).line(|l| l["thinking"] = json!("Reading first."));
    session.checkpoint("We read it.").user("next");
    session.write();
    let store = store(None, Some(&root));
    let t = store
        .open(&file(&rows(&store), &cid.to_string()), None, ccm_core::store::Generating::Draw)
        .unwrap_or_else(|e| panic!("open: {e}"))
        .transcript;
    assert_eq!(t.provider, Some(Provider::Agy));
    assert_eq!(kinds(&t.turns), ["user", "assistant", "compaction", "user"], "{:#?}", t.turns);
    let TurnKind::Assistant { blocks, .. } = &t.turns[1].kind else { panic!("{:?}", t.turns[1]) };
    let summary = Block::Thinking { text: "Reading first.".into(), summarized: true };
    assert!(matches!(&blocks[..], [thought, Block::Text { .. }] if *thought == summary), "every Agy thought is a summary: {blocks:?}");
    assert!(matches!(&t.turns[2].kind, TurnKind::Compaction { summary: Some(s), .. } if s == "We read it."), "{:?}", t.turns[2]);
}

#[test]
fn a_blank_tool_input_heads_as_the_empty_object_never_as_quotes() {
    assert_eq!(tool_summary("manage_task", ""), "{}");
    assert_eq!(tool_summary("manage_task", " "), tool_summary("manage_task", "{}"));
    assert_eq!(tool_summary("TaskList", ""), "all tasks");
    assert_eq!(tool_summary("TaskList", ""), tool_summary("TaskList", "{}"));
}

/// The live card heads an Agy call by `tool_summary` over the `rawInput` it streamed; the file must agree.
#[test]
fn an_agy_calls_settled_header_is_the_one_its_live_raw_input_gives() {
    let (_tmp, root) = temp();
    let cid = uuid::Uuid::new_v4();
    let calls = [
        ("manage_task", json!({"Action": "status", "TaskId": "task-3"})),
        ("run_command", json!({"CommandLine": "echo hi", "WaitMsBeforeAsync": 5000, "toolSummary": "Echo hi command"})),
    ];
    Fixture::new(&root, cid, "/work/app").user("go").planner("", &calls).result("ok").result("hi").write();
    let store = store(None, Some(&root));
    let t = store
        .open(&file(&rows(&store), &cid.to_string()), None, ccm_core::store::Generating::Draw)
        .unwrap_or_else(|e| panic!("open: {e}"))
        .transcript;
    let settled: Vec<(String, String)> = t
        .turns
        .iter()
        .flat_map(|t| if let TurnKind::Assistant { blocks, .. } = &t.kind { blocks.clone() } else { Vec::new() })
        .filter_map(|b| if let Block::ToolCall { name, summary, .. } = b { Some((name, summary)) } else { None })
        .collect();
    let live: Vec<(String, String)> = calls.iter().map(|(name, args)| ((*name).into(), tool_summary(name, &args.to_string()))).collect();
    assert_eq!(settled, live);
}

#[test]
fn a_task_notification_reads_as_its_summary_status_and_result() {
    let (_tmp, root) = temp();
    let note = "<task-notification>\n<status>completed</status>\n<summary>Agent did a thing</summary>\n<result>the body</result>\n</task-notification>";
    let path = write_session(&root, "-work-app", RICH_ID, &line(user(note), RICH_ID, 1, None, 0));
    let file = SessionFile { id: sid(RICH_ID), provider: Provider::Claude, path, project: "app".to_owned() };
    let t = store(None, None).open(&file, None, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("open: {e}")).transcript;
    let [turn] = t.turns.as_slice() else { panic!("{:#?}", t.turns) };
    let want =
        TurnKind::TaskNotification { text: "the body".into(), status: Some("completed".into()), summary: Some("Agent did a thing".into()) };
    assert_eq!(turn.kind, want);
    assert_eq!((turn.uuid.clone(), turn.uuids.clone()), (u(1), vec![u(1)]));
}

#[test]
fn the_stats_split_cache_writes_from_reads_and_count_each_models_efforts() {
    let (_tmp, root) = temp();
    // One assistant line per API message: opus twice at `high` and once at `max`, sonnet once with no effort recorded.
    let answer = |n: u8, model: &str, effort: Option<&str>, cache_write: u64| {
        let mut v = text_reply(&format!("msg_{n}"), "Done.");
        v["message"]["model"] = json!(model);
        v["message"]["usage"]["cache_creation_input_tokens"] = json!(cache_write);
        if let Some(e) = effort {
            v["effort"] = json!(e);
        }
        line(v, RICH_ID, n, Some(n - 1), u32::from(n))
    };
    let lines = [
        line(user("Go."), RICH_ID, 1, None, 1),
        answer(2, "claude-opus-5-5", Some("high"), 40),
        answer(3, "claude-opus-5-5", Some("max"), 0),
        answer(4, "claude-opus-5-5", Some("high"), 2),
        answer(5, "claude-sonnet-5", None, 7),
    ];
    let path = write_session(&root, "-work-app", RICH_ID, &lines.concat());
    let file = SessionFile { id: sid(RICH_ID), provider: Provider::Claude, path, project: "app".to_owned() };
    let stats =
        store(None, None).open(&file, None, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("open: {e}")).transcript.stats;
    assert_eq!((stats.cache_write_tokens, stats.cache_read_tokens), (49, 400));
    let effort = |effort: &str, lines| EffortUsage { effort: effort.into(), lines };
    let opus = ModelUsage { model: "claude-opus-5-5".into(), lines: 3, efforts: vec![effort("high", 2), effort("max", 1)] };
    let sonnet = ModelUsage { model: "claude-sonnet-5".into(), lines: 1, efforts: Vec::new() };
    assert_eq!(stats.models, [opus, sonnet]);
}

#[test]
fn open_cache_reuses_unchanged_sessions_and_refreshes_on_change() {
    let (_tmp, root) = temp();
    let first = line(user("First."), RICH_ID, 1, None, 1);
    let path = write_session(&root, "-work-app", RICH_ID, &first);
    let file = SessionFile { id: sid(RICH_ID), provider: Provider::Claude, path: path.clone(), project: "app".to_owned() };
    let cache = Arc::new(OpenCache::new());
    let s = store(Some(&root), None).with_open_cache(Arc::clone(&cache));
    let a = s.open(&file, None, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("first open: {e}"));
    let b = s.open(&file, None, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("cached open: {e}"));
    assert_eq!(a.transcript.turns.len(), 1);
    assert_eq!(b.transcript.turns, a.transcript.turns);
    let appended = format!("{first}{}", line(text_reply("msg_2", "Second."), RICH_ID, 2, Some(1), 2));
    std::fs::write(&path, appended).unwrap_or_else(|e| panic!("rewrite: {e}"));
    let c = s.open(&file, None, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("refreshed open: {e}"));
    assert_eq!(c.transcript.turns.len(), 2, "a changed file invalidates the open cache");
}
