//! The app's view of Codex sessions: sidebar rows, the rendered transcript with a fork's history, find, previews and
//! the activity probe, over the fixtures under `testdata/codex/`.

use std::collections::HashSet;

use serde_json::{json, Value};
use uuid::Uuid;

use super::testkit::{codex_line, fixture, Root};
use super::transcript::{fork_base, open};
use super::*;
use crate::session::render::{RenderedBlock, RenderedTurn};
use crate::store::paths::Roots;
use crate::store::{self, DiscoverCache, MessageFilters, Provider, SearchFile};

const PARENT: &str = "01a24d62-881b-7c73-9b4a-04823550e761";
const FORK: &str = "01a24d62-e411-7652-b8d5-f70025787fed";
const SPAWN_CHILD: &str = "01a24d63-694b-70e1-bf18-58f3b284b54e";

fn roots(dir: &Path) -> Roots {
    Roots { codex: Some(dir.to_path_buf()), ..Roots::default() }
}

fn rollout(dir: &Path, prefix: &str) -> PathBuf {
    index(dir).rollouts.into_iter().find(|r| r.id.starts_with(prefix)).unwrap_or_else(|| panic!("no {prefix}")).path
}

/// Each `item_completed` item id the rollout holds below ordinal `end`, of the kinds a transcript shows.
fn shown_items(path: &Path, end: u64) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap();
    let lines = text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok());
    let below = lines.filter(|v| v["ordinal"].as_u64().is_some_and(|o| o < end) && v["payload"]["type"] == "item_completed");
    let shown = |v: &Value| {
        let item = &v["payload"]["item"];
        let reasoning_text = item["summary_text"].as_array().is_some_and(|s| !s.is_empty());
        match item["type"].as_str() {
            Some("SubAgentActivity" | "CollabAgentToolCall") => None,
            Some("Reasoning") if !reasoning_text => None,
            _ => item["id"].as_str().map(str::to_string),
        }
    };
    below.filter_map(|v| shown(&v)).collect()
}

fn uuids(turns: &[RenderedTurn]) -> Vec<String> {
    turns.iter().flat_map(|t| t.uuids().to_vec()).collect()
}

fn calls(turns: &[RenderedTurn]) -> Vec<(String, String)> {
    let blocks = turns.iter().flat_map(|t| match t {
        RenderedTurn::Assistant { blocks, .. } => blocks.as_slice(),
        _ => &[],
    });
    blocks.filter_map(|b| if let RenderedBlock::ToolCall { id, name, .. } = b { Some((name.clone(), id.clone())) } else { None }).collect()
}

#[test]
fn discovery_lists_sessions_as_codex_rows_and_leaves_spawned_agents_and_archived_rollouts_out() {
    let root = Root::of(&["commands", "spawn", "fork"]);
    std::fs::create_dir_all(archived_dir(&root.dir)).unwrap();
    let archived = rollout(&root.dir, "01a24c05");
    std::fs::rename(&archived, archived_dir(&root.dir).join(archived.file_name().unwrap())).unwrap();

    let found = store::discover(&roots(&root.dir), &DiscoverCache::in_memory()).unwrap();
    let mut ids: Vec<String> = found.sessions.iter().map(|s| s.id.to_string()).collect();
    ids.sort();
    assert_eq!(
        ids,
        ["01a24d62-881b-7c73-9b4a-04823550e761", "01a24d62-e411-7652-b8d5-f70025787fed", "01a24d63-5351-7683-ad12-4da816810fc5"]
    );
    assert!(found.sessions.iter().all(|s| s.provider == Provider::Codex));
    assert!(!ids.iter().any(|id| id == SPAWN_CHILD), "a spawned agent opens from its parent's call");

    let fork = found.sessions.iter().find(|s| s.id.to_string() == FORK).unwrap();
    assert_eq!(fork.forked_from.as_deref(), Some(PARENT));
    assert_eq!((fork.cwd.as_deref(), fork.project_label.as_str()), (Some("/work"), "work"));
    assert!(fork.awaiting_input, "its last turn completed");
    assert!(fork.total_tokens > 0, "the last response's input is the context");
    assert!(found.tool_counts.iter().any(|t| t.name == "spawn_agent"), "{:?}", found.tool_counts);
}

#[test]
fn a_row_names_the_model_and_effort_its_last_reply_ran_on() {
    let root = Root::of(&["fork", "mixed"]);
    let found = store::discover(&roots(&root.dir), &DiscoverCache::in_memory()).unwrap();
    let ran = |prefix: &str| {
        let s = found.sessions.iter().find(|s| s.id.to_string().starts_with(prefix)).unwrap();
        (s.model.as_deref(), s.effort.as_deref())
    };
    assert_eq!(ran(FORK), (Some("gpt-6.2-sol"), Some("low")));
    assert_eq!(ran("01a24b03"), (Some("gpt-6.2-sol"), Some("xhigh")), "its first turn named no effort, its last did");
}

#[test]
fn a_fork_with_no_turn_of_its_own_names_the_model_its_parent_last_ran_on_below_the_fork() {
    let root = Root::of(&["fork"]);
    let path = rollout(&root.dir, "01a24d62-e411");
    let text = std::fs::read_to_string(&path).unwrap();
    let head = text.lines().next().unwrap();
    assert!(head.contains(r#""type":"session_meta""#), "{head}");
    std::fs::write(&path, format!("{head}\n")).unwrap();
    assert!(read(&path).unwrap().turns.iter().all(|t| t.model.is_none()), "nothing of its own names a model");
    let found = store::discover(&roots(&root.dir), &DiscoverCache::in_memory()).unwrap();
    let fork = found.sessions.iter().find(|s| s.id.to_string() == FORK).unwrap();
    assert_eq!((fork.model.as_deref(), fork.effort.as_deref()), (Some("gpt-6.2-sol"), Some("low")));
    assert!(fork.fork_boundary.is_some(), "read from the same parent turns");
}

#[test]
fn spawn_agent_supplies_the_transcript_with_only_the_calls_readable_brief() {
    let root = Root::of(&[]);
    let path = root.dir.join(format!("rollout-2026-12-10T01-00-00-{PARENT}.jsonl"));
    let at = json!("2026-12-10T01:00:00Z");
    let start = codex_line(&at, 0, "event_msg", json!({"type": "task_started", "turn_id": "turn"}));
    let brief = "Check **ordering**.\n\nExplain the gAAAA prefix.";
    for (mut args, expected) in [
        (json!({"message": brief}), Some(brief)),
        (json!({"prompt": brief}), Some(brief)),
        (json!({"message": "gAAAA", "prompt": brief}), Some(brief)),
        (json!({"message": "  gAAAA", "prompt": "gAAAA"}), None),
        (json!({"message": {"encrypted_content": "hidden"}, "prompt": "  "}), None),
        (json!({"encrypted_content": "hidden"}), None),
    ] {
        args["task_name"] = json!("review");
        let call = codex_line(&at, 1, "response_item", json!({
            "type": "function_call", "name": "spawn_agent", "call_id": "spawn", "arguments": args.to_string()
        }));
        std::fs::write(&path, format!("{start}\n{call}\n")).unwrap();
        let transcript = open(&path, String::new(), false).unwrap();
        let [RenderedTurn::Assistant { blocks, .. }] = &transcript.turns[..] else { panic!("one reply") };
        let [RenderedBlock::ToolCall { input_summary, input_full, .. }] = &blocks[..] else { panic!("one spawn") };
        assert_eq!(input_summary, "review");
        let mut want = json!({"task_name": "review"});
        if let Some(text) = expected {
            want["prompt"] = json!(text);
        }
        assert_eq!(input_full, &want, "map only readable spawn instructions to the agent card's prompt");
    }
}

#[test]
fn a_transcript_shows_commands_reasoning_and_every_item_id_once() {
    let path = rollout(&fixture("commands"), "01a24c05");
    let r = open(&path, "p".into(), false).unwrap();
    assert_eq!(r.provider, Provider::Codex);
    let ids = uuids(&r.turns);
    for item in shown_items(&path, u64::MAX) {
        assert_eq!(ids.iter().filter(|id| **id == item).count(), 1, "item {item} in {ids:?}");
    }
    let made = calls(&r.turns);
    assert!(made.iter().all(|(name, _)| name == "exec_command"), "{made:?}");
    assert!(made.iter().all(|(_, id)| id.starts_with("exec-")), "a command's block is named by its item id: {made:?}");
    let thinking = r.turns.iter().any(|t| matches!(t, RenderedTurn::Assistant { blocks, .. } if blocks.iter().any(|b| matches!(b, RenderedBlock::ThinkingSummary { .. }))));
    assert!(thinking, "the reasoning summary is a thinking summary");
    let RenderedTurn::Assistant { fork_uuid, model, .. } = &r.turns[1] else { panic!("a reply") };
    assert!(fork_uuid.starts_with("01a24c05-e7e5"), "a reply forks at its Codex turn");
    assert_eq!(model.as_deref(), Some("gpt-6.2-sol"));
}

#[test]
fn only_the_reply_ending_a_codex_turn_that_ended_names_its_fork_point() {
    let root = Root::of(&["mixed"]);
    let path = root.rollout("01a24b03");
    let forks = |path: &Path| -> Vec<(bool, String)> {
        let r = open(path, "p".into(), false).unwrap();
        let point = |t: &RenderedTurn| match t {
            RenderedTurn::Assistant { fork_uuid, .. } => Some((true, fork_uuid.clone())),
            RenderedTurn::User { fork_uuid, .. } => Some((false, fork_uuid.clone())),
            _ => None,
        };
        r.turns.iter().filter_map(point).collect()
    };
    let ended = forks(&path);
    assert!(ended.iter().all(|(reply, at)| *reply || at.is_empty()), "a prompt names no Codex turn: {ended:?}");
    let points: Vec<&String> = ended.iter().map(|(_, at)| at).filter(|at| !at.is_empty()).collect();
    assert_eq!(points.len(), 2, "one per Codex turn, on the reply that ends it: {ended:?}");

    // The last turn still running: its reply names no fork point, and the first turn's keeps its own.
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lines: Vec<&str> = text.lines().collect();
    let done = lines.iter().rposition(|l| l.contains("\"task_complete\"")).unwrap();
    lines.remove(done);
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    let running = forks(&path);
    let left: Vec<&String> = running.iter().map(|(_, at)| at).filter(|at| !at.is_empty()).collect();
    assert_eq!(left, [points[0]], "{running:?}");
}

#[test]
fn a_transcript_shows_patches_image_views_and_web_searches() {
    let r = open(&rollout(&fixture("mixed"), "01a24b03"), "p".into(), false).unwrap();
    let names: Vec<String> = calls(&r.turns).into_iter().map(|(n, _)| n).collect();
    for want in ["exec_command", "web__run", "view_image", "apply_patch"] {
        assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
    }
    let patch = r.turns.iter().find_map(|t| match t {
        RenderedTurn::Assistant { blocks, .. } => blocks.iter().find_map(|b| match b {
            RenderedBlock::ToolCall { name, input_full, .. } if name == "apply_patch" => Some(input_full.clone()),
            _ => None,
        }),
        _ => None,
    });
    let patch = patch.unwrap();
    assert!(patch["unified_diff"].as_str().unwrap().starts_with("@@ "), "{patch}");
    assert_eq!(patch["kind"], "update");
}

#[test]
fn a_fork_shows_its_parent_s_turns_once_above_its_own_and_counts_only_its_own() {
    let root = Root::of(&["fork"]);
    let path = rollout(&root.dir, "01a24d62-e411");
    let fork = open(&path, "p".into(), false).unwrap();
    let parent = open(&rollout(&root.dir, "01a24d62-881b"), "p".into(), false).unwrap();
    let parent_ids = uuids(&parent.turns);
    let all = uuids(&fork.turns);
    assert_eq!(&all[..parent_ids.len()], parent_ids.as_slice(), "the parent's turns come first");
    for id in &all {
        assert_eq!(all.iter().filter(|x| *x == id).count(), 1, "{id} shown once");
    }
    let boundary = parent.turns.last().and_then(|t| t.uuids().first().cloned());
    let base = read(&path).unwrap().meta.history_base.unwrap();
    assert_eq!((base.thread.as_str(), base.end_ordinal), (PARENT, 35));
    assert_eq!(fork_base(&path, &base).and_then(|b| b.boundary), boundary);
    assert!(boundary.is_some());
    let found = store::discover(&roots(&root.dir), &DiscoverCache::in_memory()).unwrap();
    let row = found.sessions.iter().find(|s| s.id.to_string() == FORK).unwrap();
    assert_eq!((&row.fork_boundary, &row.forked_from_message), (&boundary, &boundary), "the same turn in both transcripts");
    assert_eq!(fork.event_count, 2, "a prompt and its reply of its own");
    let own = read(&path).unwrap();
    let input: u64 = own.turns.iter().filter_map(|t| t.usage).map(|u| u.input - u.cached).sum();
    assert_eq!(fork.stats.tokens.input, input, "the parent's tokens are the parent's");

    // Archived, the parent is still read; gone, the fork stands alone.
    let parent_path = rollout(&root.dir, "01a24d62-881b");
    std::fs::create_dir_all(archived_dir(&root.dir)).unwrap();
    let moved = archived_dir(&root.dir).join(parent_path.file_name().unwrap());
    std::fs::rename(&parent_path, &moved).unwrap();
    let archived = open(&path, "p".into(), false).unwrap();
    assert_eq!(uuids(&archived.turns), all);
    std::fs::remove_file(&moved).unwrap();
    let alone = open(&path, "p".into(), false).unwrap();
    assert_eq!(fork_base(&path, &base), None);
    assert_eq!(alone.turns.len(), 2);
}

/// Each reply shows its last response's whole input, the figure the header's context reads; a fork's history keeps the
/// parent's figures above its own.
#[test]
fn each_reply_shows_the_context_its_last_response_filled() {
    let root = Root::of(&["fork"]);
    let contexts = |turns: &[RenderedTurn]| -> Vec<Option<u64>> {
        turns
            .iter()
            .filter_map(|t| match t {
                RenderedTurn::Assistant { context_tokens, .. } => Some(*context_tokens),
                _ => None,
            })
            .collect()
    };
    let parent = open(&rollout(&root.dir, "01a24d62-881b"), "p".into(), false).unwrap();
    assert_eq!(contexts(&parent.turns), [Some(16_358), Some(16_376)], "a reply over two responses shows the second's");
    assert_eq!(parent.stats.context_tokens, 16_376);
    let fork = open(&rollout(&root.dir, "01a24d62-e411"), "p".into(), false).unwrap();
    assert_eq!(contexts(&fork.turns), [Some(16_358), Some(16_376), Some(18_447)]);
}

#[test]
fn a_stopped_turn_ends_in_an_interrupted_marker() {
    let r = open(&rollout(&fixture("interrupt"), "01a24d64"), "p".into(), false).unwrap();
    assert!(matches!(r.turns.last(), Some(RenderedTurn::Interrupted { .. })), "{:?}", r.turns.last());
}

#[test]
fn find_and_previews_read_codex_turns() {
    let root = Root::of(&["fork"]);
    let path = rollout(&root.dir, "01a24d62-e411");
    let session_id = Uuid::parse_str(FORK).unwrap();
    let opened = open(&path, String::new(), false).unwrap();
    let RenderedTurn::User { text, uuid, .. } = &opened.turns[opened.turns.len() - 2] else { panic!("the fork's prompt") };
    let word = text.split_whitespace().max_by_key(|w| w.len()).unwrap().to_lowercase();
    let sf = SearchFile { path: path.clone(), session_id, only_uuids: None };
    let filters = MessageFilters { text: word.clone(), limit: 10, ..MessageFilters::default() };
    let (hits, _) = store::search_messages(std::slice::from_ref(&sf), &filters);
    assert!(hits.iter().any(|h| h.uuid.map(|u| u.to_string()).as_ref() == Some(uuid)), "{word}: {hits:?}");
    let absent = MessageFilters { text: "zzz-not-there".into(), limit: 10, ..MessageFilters::default() };
    assert!(store::search_messages(&[sf], &absent).0.is_empty());

    let wanted: HashSet<Uuid> = [Uuid::parse_str(uuid).unwrap()].into();
    let previews = store::message_previews(&path, &wanted);
    assert_eq!(previews.len(), 1);
}

#[test]
fn the_activity_probe_reads_a_fresh_rollout_and_whether_its_turn_still_runs() {
    let root = Root::of(&["resume"]);
    let path = rollout(&root.dir, "01a24d62-881b");
    let text = std::fs::read_to_string(&path).unwrap();
    // Cut before the last `task_complete`: a turn still running.
    let cut: Vec<&str> = text.lines().take_while(|l| !l.contains("\"ordinal\":34,")).collect();
    std::fs::write(&path, cut.join("\n") + "\n").unwrap();
    let probe = || store::scan_activity(&roots(&root.dir), 60);
    let running = probe();
    assert_eq!(running.len(), 1);
    assert!(!running[0].awaiting_input && running[0].external.is_none());
    std::fs::write(&path, &text).unwrap();
    assert!(probe()[0].awaiting_input, "its turn completed");
    let before = store::dir_signature(&roots(&root.dir));
    std::fs::write(&path, text.clone() + &text.lines().last().unwrap().replace("\"ordinal\":34", "\"ordinal\":35") + "\n").unwrap();
    assert_ne!(store::dir_signature(&roots(&root.dir)), before, "a grown rollout changes the signature");
}

/// Moves `path` into `dir` under `root`, made as needed, and answers its new path.
fn move_into(root: &Path, dir: &str, path: &Path) -> PathBuf {
    let to = root.join(dir);
    std::fs::create_dir_all(&to).unwrap();
    let moved = to.join(path.file_name().unwrap());
    std::fs::rename(path, &moved).unwrap();
    moved
}

#[test]
fn a_reverted_thread_is_one_row_whose_file_is_its_newest_rollout() {
    let root = Root::of(&["commands"]);
    let old = rollout(&root.dir, "01a24c05");
    let id = rollout_id(&old).unwrap().to_string();
    // Codex writes a reverted thread a new rollout under the same id, named for when it was written.
    let newer = old.with_file_name(format!("rollout-2026-12-06T23-59-00-{id}.jsonl"));
    std::fs::write(&newer, std::fs::read_to_string(&old).unwrap()).unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    std::fs::File::options().write(true).open(&newer).unwrap().set_modified(later).unwrap();

    let found = store::discover(&roots(&root.dir), &DiscoverCache::in_memory()).unwrap();
    let rows: Vec<&PathBuf> = found.sessions.iter().filter(|s| s.id.to_string() == id).map(|s| &s.file_path).collect();
    assert_eq!(rows, [&newer], "one row, on the newest rollout");
    assert_eq!(index(&root.dir).get(&id).map(|r| r.path.clone()), Some(newer.clone()), "what open and follow read");
    assert_eq!(index(&root.dir).rollouts.iter().filter(|r| r.id == id).count(), 1);
}

#[test]
fn a_parent_archived_from_an_older_day_is_found_in_the_archive_after_its_walk_was_cached() {
    let root = Root::of(&["fork"]);
    let parent = move_into(&root.dir, "sessions/2026/12/01", &rollout(&root.dir, "01a24d62-881b"));
    let fork = rollout(&root.dir, "01a24d62-e411");
    assert_eq!(super::transcript::find_rollout(&root.dir, PARENT), Some(parent.clone()), "listed, and the walk cached");
    let archived = move_into(&root.dir, "archived_sessions", &parent);
    assert_eq!(super::transcript::find_rollout(&root.dir, PARENT), Some(archived));
    assert!(index(&root.dir).get(PARENT).is_none(), "the stale walk is refreshed");
    let base = read(&fork).unwrap().meta.history_base.unwrap();
    assert!(fork_base(&fork, &base).is_some_and(|b| b.boundary.is_some()), "the fork still reads its parent's turns");
}

#[test]
fn a_warm_index_lists_a_rollout_restored_to_an_existing_older_day() {
    let root = Root::of(&["commands", "fork"]);
    let original = root.rollout("01a24c05");
    let id = rollout_id(&original).unwrap().to_string();
    let archived = move_into(&root.dir, "archived_sessions", &original);
    let cache = DiscoverCache::in_memory();
    let discover = || store::discover(&roots(&root.dir), &cache).unwrap().sessions;
    assert!(!discover().iter().any(|s| s.file_path == original));

    std::fs::rename(archived, &original).unwrap();
    assert!(discover().iter().any(|s| s.file_path == original), "unarchive changes only the older day's entries");
    assert_eq!(index(&root.dir).get(&id).unwrap().path, original);
}

#[test]
fn a_warm_index_finds_a_new_day_in_an_older_month() {
    let root = Root::of(&["fork"]);
    std::fs::create_dir_all(root.dir.join("sessions/2026/11/01")).unwrap();
    let archived = move_into(&root.dir, "archived_sessions", &root.rollout(PARENT));
    assert!(index(&root.dir).get(PARENT).is_none());

    let added = move_into(&root.dir, "sessions/2026/11/02", &archived);
    assert_eq!(index(&root.dir).get(PARENT).map(|r| r.path.clone()), Some(added), "a new day changes its containing month");
}

#[test]
fn an_agent_listed_before_its_header_was_written_leaves_the_list_once_it_is() {
    let root = Root::of(&["spawn"]);
    let child = "01a24d70-0000-7000-8000-00000000c0de";
    let path = root.dir.join(format!("sessions/2026/12/07/rollout-2026-12-07T04-00-00-{child}.jsonl"));
    std::fs::write(&path, "").unwrap();
    let sessions = |root: &Path| index(root).sessions().map(|r| r.id.clone()).collect::<Vec<_>>();
    assert!(sessions(&root.dir).contains(&child.to_string()), "nothing says it is an agent yet");
    let meta =
        json!({ "id": child, "thread_source": "subagent", "parent_thread_id": "01a24d63-5351-7683-ad12-4da816810fc5", "cwd": "/work" });
    std::fs::write(&path, super::testkit::codex_line(&json!("2026-12-07T04:00:00Z"), 0, "session_meta", meta) + "\n").unwrap();
    assert!(!sessions(&root.dir).contains(&child.to_string()), "its header landed: a child, not a row");
    assert_eq!(index(&root.dir).get(child).and_then(|r| r.parent.clone()).as_deref(), Some("01a24d63-5351-7683-ad12-4da816810fc5"));
}

#[test]
fn find_reads_a_fork_s_inherited_turns_and_a_bookmark_on_one() {
    let root = Root::of(&["fork"]);
    let fork = rollout(&root.dir, "01a24d62-e411");
    let session_id = Uuid::parse_str(FORK).unwrap();
    let parent = open(&rollout(&root.dir, "01a24d62-881b"), String::new(), false).unwrap();
    let RenderedTurn::User { uuid: inherited, .. } = &parent.turns[0] else { panic!("the parent's first prompt") };
    let inherited = Uuid::parse_str(inherited).unwrap();
    let search = |only: Option<Vec<Uuid>>, text: &str| {
        let sf = SearchFile { path: fork.clone(), session_id, only_uuids: only };
        store::search_messages(&[sf], &MessageFilters { text: text.into(), limit: 10, ..MessageFilters::default() }).0
    };
    let hits = search(None, "base done");
    assert!(hits.iter().any(|h| h.session_id == session_id && h.role == "user" && h.uuid == Some(inherited)), "{hits:?}");
    let bookmarked = search(Some(vec![inherited]), "");
    assert_eq!(bookmarked.iter().map(|h| h.uuid).collect::<Vec<_>>(), [Some(inherited)], "a bookmark on an inherited turn");
    assert!(search(None, "zzz-in-neither-file").is_empty());
}

#[test]
fn stored_prompt_images_follow_user_content_only_when_requested() {
    let root = Root::of(&[]);
    let path = root.dir.join(format!("rollout-test-{PARENT}.jsonl"));
    let local = root.dir.join("clipboard.png");
    std::fs::write(&local, b"a").unwrap();
    let link = root.dir.join("link.png");
    let text = root.dir.join("notes.txt");
    std::fs::write(&text, b"private").unwrap();
    std::os::unix::fs::symlink(&text, &link).unwrap();
    let large = root.dir.join("large.png");
    std::fs::File::create(&large).unwrap().set_len(crate::image_file::MAX_IMAGE_BYTES + 1).unwrap();
    let prompt = json!({"type":"item_completed","turn_id":"t","item":{"type":"UserMessage","id":"prompt","content":[
        {"type":"local_image","path":local},
        {"type":"text","text":"[Image #1] compare"},
        {"type":"image","image_url":"data:image/jpeg;base64,Yg=="},
        {"type":"local_image","path":link},
        {"type":"local_image","path":large},
        {"type":"image","image_url":"https://example.invalid/pic.png"},
        {"type":"image","image_url":"data:image/png;base64,!!!"},
        {"type":"image","image_url":"data:text/plain;base64,ZA=="},
        {"type":"input_image","image_url":"data:image/webp;base64,Yw=="}
    ]}});
    std::fs::write(&path, testkit::codex_line(&json!("2026-12-12T00:00:00Z"), 3, "event_msg", prompt)).unwrap();
    for with_images in [false, true] {
        let session = open(&path, "test".into(), with_images).unwrap();
        let [RenderedTurn::User { text, images, uuid, .. }] = session.turns.as_slice() else { panic!("one saved prompt") };
        assert_eq!(uuid, "prompt");
        assert_eq!(text, "[Image #1] compare");
        let found: Vec<_> = images.iter().map(|i| (i.media_type.as_str(), i.data.as_str())).collect();
        let expected = [("image/png", "YQ=="), ("image/jpeg", "Yg=="), ("image/webp", "Yw==")];
        assert_eq!(found, if with_images { &expected[..] } else { &[] }, "load only safe prompt images in attachment order");
    }
}

#[test]
fn stored_prompt_images_use_only_the_adjacent_user_record_for_missing_files() {
    let root = Root::of(&[]);
    let path = root.dir.join(format!("rollout-test-{PARENT}.jsonl"));
    let line = |n, kind, payload| testkit::codex_line(&json!("2026-12-12T00:00:00Z"), n, kind, payload);
    let message = |n, role| line(n, "response_item", json!({"type":"message","role":role,"id":"msg_raw","content":[
        {"type":"input_text","text":"<image>"},
        {"type":"input_image","image_url":"data:image/png;base64,YQ==","detail":"auto"},
        {"type":"input_text","text":"</image>"},
        {"type":"input_text","text":"[Image #1] inspect"}
    ]}));
    let prompt = |n, id| line(n, "event_msg", json!({"type":"item_completed","turn_id":"t","item":{"type":"UserMessage","id":id,"content":[
        {"type":"local_image","path":root.dir.join("gone.png")},{"type":"text","text":"[Image #1] inspect"}
    ]}}));
    let lines = [
        line(1, "event_msg", json!({"type":"task_started","turn_id":"t"})),
        message(2, "user"), prompt(3, "first"), prompt(4, "second"),
        message(5, "assistant"), prompt(6, "third"),
        message(7, "user"), line(8, "response_item", json!({"type":"reasoning"})), prompt(9, "fourth"),
        message(10, "user"), prompt(12, "ordinal-gap"),
        message(13, "user"), line(14, "event_msg", json!({"type":"item_completed","turn_id":"t","item":{
            "type":"UserMessage","id":"count-mismatch","content":[
                {"type":"local_image","path":root.dir.join("one.png")},{"type":"local_image","path":root.dir.join("two.png")}
            ]
        }})),
    ];
    std::fs::write(&path, lines.join("\n")).unwrap();
    for with_images in [false, true] {
        let session = open(&path, "test".into(), with_images).unwrap();
        assert_eq!(session.turns.len(), 6);
        for turn in &session.turns {
            let RenderedTurn::User { uuid, images, .. } = turn else { panic!("only prompts") };
            let data: Vec<_> = images.iter().map(|i| i.data.as_str()).collect();
            let expected = (with_images && uuid == "first").then_some("YQ==");
            assert_eq!(data, expected.as_slice(), "match embedded input images to their own prompt ({uuid})");
        }
    }
}

#[test]
fn stored_prompt_images_require_matching_text_turn_and_user_provenance() {
    let root = Root::of(&[]);
    let path = root.dir.join(format!("rollout-test-{PARENT}.jsonl"));
    let local = root.dir.join("clipboard.png");
    let line = |n, kind, payload| testkit::codex_line(&json!("2026-12-12T00:00:00Z"), n, kind, payload);
    let prompt = line(12, "event_msg", json!({"type":"item_completed","turn_id":"turn","item":{
        "type":"UserMessage","id":"prompt","content":[
            {"type":"local_image","path":local},{"type":"text","text":"[Image #1] inspect"}
        ]
    }}));
    let saved = json!({"ordinal":11,"type":"response_item","payload":{
        "type":"message","role":"user","id":"msg_raw","content":[
            {"type":"input_text","text":format!("<image name=\"Image #1\" path=\"{}\">", local.display())},
            {"type":"input_image","image_url":"data:image/png;base64,YQ=="},
            {"type":"input_text","text":"</image>"},
            {"type":"input_text","text":"[Image #1] inspect"}
        ],
        "internal_chat_message_metadata_passthrough":{"turn_id":"turn",
            "content_item_kinds":["user.text","user.image","user.text","user.text"],
            "content_item_metadata":[{"provenance":{"type":"user"}},{"provenance":{"type":"user"}},
                {"provenance":{"type":"user"}},{"provenance":{"type":"user"}}]}
    },"metadata":{"retained_source":{"id":{"message_id":"msg_raw","turn_id":"turn","role":"user"}}}});
    let images = |raw: &Value| {
        std::fs::write(&path, format!("{raw}\n{prompt}\n")).unwrap();
        let session = open(&path, "test".into(), true).unwrap();
        let Some(RenderedTurn::User { images, .. }) = session.turns.into_iter().next() else { panic!("one saved prompt") };
        images.into_iter().map(|i| i.data).collect::<Vec<_>>()
    };
    for (field, value) in [
        ("/payload/content/3/text", "different prompt"),
        ("/metadata/retained_source/id/turn_id", "other"),
        ("/metadata/retained_source/id/message_id", "other"),
        ("/payload/internal_chat_message_metadata_passthrough/turn_id", "other"),
        ("/payload/internal_chat_message_metadata_passthrough/content_item_metadata/1/provenance/type", "harness"),
        ("/payload/internal_chat_message_metadata_passthrough/content_item_kinds/1", "tool.image"),
    ] {
        let mut unrelated = saved.clone();
        *unrelated.pointer_mut(field).unwrap() = json!(value);
        assert!(images(&unrelated).is_empty(), "reject an adjacent raw image when {field} disagrees with the prompt");
    }
    std::fs::write(&local, b"changed").unwrap();
    assert_eq!(images(&saved), ["YQ=="], "the recorded image wins over a reused clipboard path");
    let mut broken = saved;
    broken["payload"]["content"][1]["image_url"] = json!("data:image/png;base64,!!!");
    assert!(images(&broken).is_empty(), "an invalid recording must not expose the contents of a reused clipboard path");
}

#[test]
fn image_views_use_their_own_wrappers_previews_even_after_the_files_disappear() {
    let root = Root::of(&[]);
    let path = root.dir.join(format!("rollout-test-{PARENT}.jsonl"));
    let line = |kind, payload| testkit::codex_line(&json!("2026-12-12T00:00:00Z"), 1, kind, payload);
    let start = |id| line("response_item", json!({"type":"custom_tool_call","name":"exec","call_id":id}));
    let view = |id| line("event_msg", json!({"type":"item_completed","turn_id":"t","item":{"type":"ImageView","id":id,"path":"gone.png"}}));
    let end = |id| line("response_item", json!({"type":"custom_tool_call_output","call_id":id,"output":[
        {"type":"input_text","text":"two previews"},
        {"type":"input_image","image_url":"data:image/png;base64,YQ=="},
        {"type":"input_image","image_url":"data:image/png;base64,Yg=="}]}));
    let lines = [
        line("event_msg", json!({"type":"task_started","turn_id":"t"})),
        start("a"), view("first"), view("second"), end("a"),
        start("b"), view("unmatched"), end("b"),
        start("c"), start("d"), view("ambiguous"), view("also-ambiguous"), end("c"), end("d"),
        line("response_item", json!({"type":"function_call","name":"capture","call_id":"direct","arguments":"{}"})),
        end("direct"),
    ];
    std::fs::write(&path, lines.join("\n")).unwrap();
    for with_images in [true, false] {
        let session = open(&path, "test".into(), with_images).unwrap();
        let RenderedTurn::Assistant { blocks, .. } = &session.turns[0] else { panic!("no reply") };
        assert_eq!(blocks.len(), 6);
        for block in blocks {
            let RenderedBlock::ToolCall { id, result: Some(r), .. } = block else { panic!("missing call") };
            if id == "direct" {
                assert_eq!(r.images.len(), if with_images { 2 } else { 0 });
                assert_eq!(r.text, "two previews");
                continue;
            }
            let expected = match (id.as_str(), with_images) {
                ("first", true) => Some("YQ=="),
                ("second", true) => Some("Yg=="),
                _ => None,
            };
            assert_eq!(r.images.first().map(|i| i.data.as_str()), expected, "{id}");
            assert_eq!(r.text == "Image unavailable", with_images && expected.is_none());
        }
    }
}

#[test]
fn web_calls_render_the_recorded_action_and_results() {
    let root = Root::of(&[]);
    let path = root.dir.join(format!("rollout-test-{PARENT}.jsonl"));
    let cases: Vec<Value> = serde_json::from_str(include_str!("../../../testdata/codex/web.json")).unwrap();
    let lines: Vec<_> = cases.iter().enumerate().map(|(id, case)| {
        let mut item = case["item"].clone();
        item["type"] = json!("Extension");
        item["kind"] = json!("web.search");
        item["id"] = json!(id.to_string());
        let payload = json!({"type":"item_completed", "turn_id":"t", "item":item});
        testkit::codex_line(&json!("2026-12-12T00:00:00Z"), id as u64, "event_msg", payload)
    }).collect();
    std::fs::write(&path, lines.join("\n")).unwrap();
    let session = open(&path, "test".into(), false).unwrap();
    let RenderedTurn::Assistant { blocks, .. } = &session.turns[0] else { panic!("no reply") };
    assert_eq!(blocks.len(), cases.len());
    for (block, case) in blocks.iter().zip(cases) {
        let RenderedBlock::ToolCall { name, input_summary, input_full, result: Some(r), .. } = block else { panic!("missing web call") };
        assert_eq!(name, "web__run");
        assert_eq!(input_summary, &case["summary"]);
        assert_eq!(input_full, &case["input"]);
        assert_eq!(r.text, case["output"]);
    }
}
