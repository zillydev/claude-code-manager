//! The transcript fixtures hold what their pictures need: `cards` every turn kind and tool card of both CLIs, headers
//! summarized by the store's rule (also on what the fake driver writes), and `long-session` a mark lane's marks.

use std::collections::BTreeSet;

use ccm_core::fake::{Beat, DriverScript, FakeDriverFactory, Reply, ScenarioData, scenario_data};
use ccm_domain::appearance::is_answered_ask;
use ccm_domain::backend::transcript::{Block, Transcript, Turn, TurnKind};
use ccm_domain::marks::{MarkInput, collect_marks, derived_refs};
use ccm_domain::{Provider, SessionId};

use super::{Host, session};

fn scenario(name: &str) -> ScenarioData {
    scenario_data(name).unwrap_or_else(|| panic!("no scenario {name}"))
}

fn titled<'a>(data: &'a ScenarioData, title: &str) -> &'a Transcript {
    data.transcripts.values().find(|t| t.title == title).unwrap_or_else(|| panic!("{}: no session {title:?}", data.name))
}

fn kind_name(t: &Turn) -> String {
    format!("{:?}", t.kind).split([' ', '{']).next().unwrap_or_default().to_owned()
}

fn blocks(t: &Transcript) -> impl Iterator<Item = &Block> {
    t.turns.iter().flat_map(|turn| match &turn.kind {
        TurnKind::Assistant { blocks, .. } => blocks.as_slice(),
        _ => &[],
    })
}

fn tools(t: &Transcript) -> BTreeSet<&str> {
    blocks(t).filter_map(|b| if let Block::ToolCall { name, .. } = b { Some(name.as_str()) } else { None }).collect()
}

fn summary_of<'a>(t: &'a Transcript, tool: &str) -> &'a str {
    blocks(t)
        .find_map(|b| match b {
            Block::ToolCall { name, summary, .. } if name == tool => Some(summary.as_str()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {tool} call"))
}

#[test]
fn the_claude_cards_session_holds_every_turn_kind_and_tool_card() {
    let data = scenario("cards");
    let t = titled(&data, "Every Claude card");
    let kinds: BTreeSet<String> = t.turns.iter().map(kind_name).collect();
    assert_eq!(kinds.len(), 10, "{kinds:?}");
    let want = [
        "Edit",
        "Write",
        "MultiEdit",
        "NotebookEdit",
        "Bash",
        "Read",
        "Grep",
        "Glob",
        "WebFetch",
        "WebSearch",
        "TodoWrite",
        "ExitPlanMode",
        "TaskCreate",
        "TaskUpdate",
        "TaskGet",
        "TaskList",
        "TaskOutput",
        "TaskStop",
        "Skill",
        "Agent",
        "Task",
        "SendMessage",
        "Workflow",
        "AskUserQuestion",
        "mcp__deployer-prod__fetch_app_logs",
    ];
    let have = tools(t);
    assert!(want.iter().all(|w| have.contains(w)), "missing {:?}", want.iter().filter(|w| !have.contains(*w)).collect::<Vec<_>>());

    let results: Vec<_> =
        blocks(t).filter_map(|b| if let Block::ToolCall { result, .. } = b { Some(result.as_ref()) } else { None }).collect();
    assert!(results.iter().any(Option::is_none), "a call that never got a result");
    assert!(results.iter().flatten().any(|r| r.is_error), "an error result");
    assert!(results.iter().flatten().any(|r| !r.images.is_empty()), "a result image");
    assert!(results.iter().flatten().any(|r| r.file_changes.as_ref().is_some_and(|c| c.more > 0 && c.files.iter().any(|f| f.created))));
    let asks: Vec<bool> = blocks(t)
        .filter_map(|b| match b {
            Block::ToolCall { name, result, .. } if name == "AskUserQuestion" => Some(is_answered_ask(name, result.as_ref())),
            _ => None,
        })
        .collect();
    assert_eq!(asks, [true, true, true, false], "answered, typed, dismissed, open");

    let user_images = t.turns.iter().any(|turn| matches!(&turn.kind, TurnKind::User { images, .. } if !images.is_empty()));
    assert!(user_images, "a pasted image");
    let thinking: BTreeSet<bool> =
        blocks(t).filter_map(|b| if let Block::Thinking { summarized, .. } = b { Some(*summarized) } else { None }).collect();
    assert_eq!(thinking, BTreeSet::from([false, true]), "real and summarized thinking");
    assert!(blocks(t).any(|b| matches!(b, Block::Narration { .. })));
    assert!(blocks(t).any(|b| matches!(b, Block::Text { text } if text.contains("★ Insight"))));
    assert!(
        blocks(t)
            .any(|b| matches!(b, Block::Text { text } if text.contains("\n## ") && text.contains("](https://") && text.contains("- [x]")))
    );

    let peers: BTreeSet<String> = t
        .turns
        .iter()
        .filter_map(|turn| match &turn.kind {
            TurnKind::PeerMessage { kind, color, tag, .. } => Some(format!("{kind:?}/{}/{}", color.is_some(), tag.is_some())),
            _ => None,
        })
        .collect();
    for want in ["Subagent/false/false", "Session/false/false", "Teammate/true/true", "Teammate/true/false"] {
        assert!(peers.contains(want), "{want} in {peers:?}");
    }
    let statuses: BTreeSet<&str> = t
        .turns
        .iter()
        .filter_map(|turn| match &turn.kind {
            TurnKind::TaskNotification { status, summary: Some(_), .. } => status.as_deref(),
            _ => None,
        })
        .collect();
    assert_eq!(statuses, BTreeSet::from(["completed", "failed", "stopped"]));
    assert!(t.turns.iter().any(|turn| matches!(&turn.kind, TurnKind::Bash { stderr: Some(_), .. })), "! stderr");
    assert!(t.turns.iter().any(|turn| matches!(&turn.kind, TurnKind::Compaction { summary: Some(s), .. } if s.lines().count() > 20)));
    let models: BTreeSet<(&str, Option<&str>)> = t
        .stats
        .models
        .iter()
        .flat_map(|m| {
            let efforts = m.efforts.iter().map(|e| Some(e.effort.as_str()));
            efforts.chain([None]).map(|e| (m.model.as_str(), e)).collect::<Vec<_>>()
        })
        .collect();
    assert!(t.stats.models.len() >= 3 && models.iter().filter(|(_, e)| e.is_some()).count() >= 4, "{:?}", t.stats.models);
}

#[test]
fn the_agy_cards_session_holds_every_agy_tool() {
    let data = scenario("cards");
    let t = titled(&data, "Every Agy card");
    assert_eq!(data.rows.iter().find(|r| r.id == t.session).map(|r| r.provider), Some(Provider::Agy));
    let want = [
        "run_command",
        "replace_file_content",
        "multi_replace_file_content",
        "write_to_file",
        "edit_file",
        "write_file",
        "view_file",
        "grep_search",
        "find_by_name",
        "list_dir",
        "search_web",
        "read_url_content",
        "invoke_subagent",
        "define_subagent",
        "send_message",
        "post_message",
        "manage_task",
        "schedule",
        "update_steps",
        "ask_question",
        "run_workflow",
    ];
    let have = tools(t);
    assert!(want.iter().all(|w| have.contains(w)), "missing {:?}", want.iter().filter(|w| !have.contains(*w)).collect::<Vec<_>>());
    assert!(blocks(t).any(|b| matches!(b, Block::Text { text } if text == "[Canceled by user]")));
    assert!(blocks(t).all(|b| !matches!(b, Block::Thinking { summarized: false, .. })), "every Agy thought is a summary");
    let models: Vec<&str> = t.stats.models.iter().map(|m| m.model.as_str()).collect();
    assert!(models.contains(&"gemini-3-pro") && models.contains(&"gemini-3-flash"), "Agy keeps its own models: {models:?}");
    assert!(t.turns.iter().all(|turn| turn.message_ids.is_empty()), "Agy steps carry no API ids");
    assert_eq!(t.stats.cache_write_tokens, 0, "Agy records no cache writes");
    assert!(titled(&data, "Every Claude card").stats.cache_write_tokens > 0, "Claude does");
}

#[test]
fn headers_read_as_the_store_summarizes_them() {
    let data = scenario("cards");
    let claude = titled(&data, "Every Claude card");
    assert_eq!(summary_of(claude, "Edit"), "/fake/code/core/src/cache.rs");
    assert_eq!(summary_of(claude, "TaskList"), "all tasks");
    assert_eq!(summary_of(claude, "Skill"), "verify-ui · check the **transcript**");
    assert_eq!(summary_of(claude, "AskUserQuestion"), "Which database?");
    let agy = titled(&data, "Every Agy card");
    assert_eq!(summary_of(agy, "update_steps"), "Read");
    assert_eq!(summary_of(agy, "invoke_subagent"), "researcher");
    for name in ["inbox", "long-session", "torture-formatting"] {
        let data = scenario(name);
        for t in data.transcripts.values() {
            assert!(
                blocks(t).all(|b| !matches!(b, Block::ToolCall { summary, .. } if summary.starts_with("{\""))),
                "{name}: a raw JSON header"
            );
        }
    }

    let factory = FakeDriverFactory::new();
    let id = session(0xc9);
    let reply = Reply::new(vec![Beat::tool("Bash", r#"{"command":"cargo build","description":"Build"}"#, "ok"), Beat::text("Built.")]);
    factory.script(id.clone(), DriverScript::claude(vec![reply]));
    let mut host = Host::start(&factory, Provider::Claude, id).unwrap_or_else(|e| panic!("{e}"));
    host.prompt("build", false);
    host.settle();
    let live = Transcript { turns: host.turns(), ..claude.clone() };
    assert_eq!(summary_of(&live, "Bash"), "cargo build", "the live driver writes the store's header");
}

#[test]
fn the_long_session_carries_fork_bookmark_and_origin_marks() {
    let data = scenario("long-session");
    let parent = titled(&data, "Migrate every module");
    let meta = &data.meta.sessions[parent.session.as_str()];
    let derived = derived_refs(&data.rows, &parent.session);
    let all: Vec<usize> = (0..parent.turns.len()).collect();
    let input = MarkInput { all: &parent.turns, visible: &all, derived: &derived, bookmarks: &meta.bookmarks, lineage: None };
    let marks = collect_marks(input);
    assert!(marks.marks.iter().any(|m| m.forks.len() == 2), "two forks at one reply");
    assert_eq!(marks.marks.iter().filter(|m| m.bookmarked).count(), meta.bookmarks.len());
    assert!(derived.iter().any(|r| r.kind == ccm_domain::marks::RefKind::Copied), "a copy too");

    let conversation = ccm_domain::appearance::by_id("conversation").kept(&parent.turns);
    let hidden = collect_marks(MarkInput { visible: &conversation, ..input });
    assert!(hidden.marks.iter().any(|m| m.hidden && m.bookmarked), "a bookmark the mode hides moves up a turn");
    for uuid in &meta.bookmarks {
        let Some(turn) = parent.turns.iter().find(|t| &t.uuid == uuid) else { panic!("bookmark {uuid} is on no turn") };
        let uuidless = matches!(turn.kind, TurnKind::System { .. } | TurnKind::ApiError { .. } | TurnKind::Compaction { .. });
        assert!(!uuidless, "{uuid}: the real store gives a {} line no uuid, so it cannot be bookmarked", kind_name(turn));
    }
    let kinds: Vec<String> = meta.bookmarks.iter().filter_map(|u| parent.turns.iter().find(|t| &t.uuid == u)).map(kind_name).collect();
    assert!(kinds.iter().any(|k| k == "TaskNotification"), "the mode-hidden bookmark is a task notification: {kinds:?}");

    let fork = titled(&data, "Migrate with a macro");
    let row = data.rows.iter().find(|r| r.id == fork.session).unwrap_or_else(|| panic!("no fork row"));
    let fork_all: Vec<usize> = (0..fork.turns.len()).collect();
    let own = MarkInput { all: &fork.turns, visible: &fork_all, derived: &[], bookmarks: &[], lineage: Some(&row.lineage) };
    assert!(collect_marks(own).marks.iter().any(|m| m.origin.is_some()), "the fork's ⮌ origin");
    let ids: BTreeSet<&SessionId> = data.rows.iter().map(|r| &r.id).collect();
    assert_eq!(ids.len(), 4);
}

#[test]
fn the_torture_scenario_adds_a_huge_diff_rtl_prompts_long_urls_and_a_long_session() {
    let data = scenario("torture-formatting");
    let first = titled(&data, "Torture the renderer");
    let huge = blocks(first).find_map(|b| match b {
        Block::ToolCall { name, input_json, .. } if name == "Edit" && input_json.len() > 100_000 => Some(input_json.clone()),
        _ => None,
    });
    let huge: serde_json::Value = serde_json::from_str(&huge.unwrap_or_else(|| panic!("no huge Edit"))).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(huge["old_string"].as_str().map(|s| s.lines().count()), Some(2_000));
    let prompts: Vec<&str> =
        first.turns.iter().filter_map(|t| if let TurnKind::User { text, .. } = &t.kind { Some(text.as_str()) } else { None }).collect();
    let script = |range: std::ops::RangeInclusive<char>| {
        prompts.iter().any(|p| !p.is_empty() && p.chars().filter(|c| c.is_alphabetic()).all(|c| range.contains(&c)))
    };
    assert!(script('\u{0600}'..='\u{06ff}') && script('\u{0590}'..='\u{05ff}'), "an Arabic and a Hebrew prompt");
    let texts = blocks(first).filter_map(|b| if let Block::Text { text } = b { Some(text.as_str()) } else { None });
    let texts: Vec<&str> = texts.collect();
    assert!(texts.iter().any(|t| t.split_whitespace().any(|w| w.starts_with("https://") && w.len() > 1_000)), "a long URL");
    assert!(texts.iter().any(|t| t.lines().any(|l| l.matches('>').count() >= 6 && l.contains("- [ ]"))), "lists deep in quotes");
    let lengthy = titled(&data, "Torture at length");
    assert!(lengthy.turns.len() >= 2_000);
    assert!(lengthy.turns.iter().any(|t| matches!(&t.kind, TurnKind::Bash { stderr: Some(_), output: None, .. })));
    let builds: BTreeSet<bool> = blocks(lengthy)
        .filter_map(|b| match b {
            Block::ToolCall { name, result: Some(r), .. } if name == "Bash" => Some(r.is_error),
            _ => None,
        })
        .collect();
    assert_eq!(builds, BTreeSet::from([false, true]), "some builds fail and some pass");
    assert_eq!(data.rows.first().map(|r| &r.id), Some(&first.session), "the renderer session stays the newest row, so it opens first");
}
