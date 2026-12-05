use serde_json::json;

use super::*;
use crate::session::reader::treekit::*;

#[test]
fn each_board_line_is_a_turn_numbered_by_seq_and_addressed_by_its_request_id() {
    let tmp = Tmp::new("board");
    let root = agy(&tmp);
    let doc = open(&swarm_dir(&root, COORD).join("board.jsonl")).unwrap();
    let turns: Vec<(usize, Kind, &str, String)> = doc.turns.iter().map(|t| (t.n, t.kind, t.id.as_str(), t.prose())).collect();
    assert_eq!(
        turns,
        [
            (1, Kind::Brief, "beef0001", "coordinator: @stage2-integrator go".to_string()),
            (2, Kind::Post, "beef0002", "stage2-integrator: done".to_string()),
        ]
    );
    assert_eq!(doc.resolve("beef0002").unwrap().turn, 1, "a request id prefix names its line");
    let local = Local.from_local_datetime(&NaiveDateTime::parse_from_str("2026-12-01 01:07:51", "%Y-%m-%d %H:%M:%S").unwrap()).unwrap();
    assert_eq!(doc.turns[0].ts, Some(local.with_timezone(&Utc)), "a board time is local");
    assert_eq!((doc.session_id.as_str(), doc.title.as_str(), doc.provider), ("board", "KB Full Audit", Provider::Agy));
    assert_eq!(doc.origin.kind, DocKind::SwarmBoard);

    let meta = &doc.origin.meta;
    assert_eq!((meta["swarm_id"].clone(), meta["backend"].clone(), meta["posts"].clone()), (json!(COORD), json!("local"), json!(2)));
    assert_eq!((meta["goal"]["title"].clone(), meta["tasks"].clone()), (json!("Audit the KB"), json!({"stage2-integrator": "integrate"})));
    assert_eq!(
        meta["members"][1],
        json!({"name": "stage2-integrator", "conversation_id": WORKER, "role": "worker", "model": "gemini-4-neon-high",
               "workspace_mode": "inherit", "phase": "KILLED", "last_read_seq": 2, "killed": true})
    );
    assert!(!meta.contains_key("inherited_from") && !meta.contains_key("warning"));
}

#[test]
fn a_fork_s_board_names_the_session_running_its_swarm() {
    let tmp = Tmp::new("board-fork");
    let root = agy(&tmp);
    let doc = open(&swarm_dir(&root, FORK).join("board.jsonl")).unwrap();
    assert_eq!(doc.origin.meta["inherited_from"], json!(COORD));
    assert_eq!(doc.turns.len(), 2);
}

#[test]
fn a_board_with_gaps_keeps_seq_order_and_says_so_and_an_untitled_roster_takes_the_goal() {
    let tmp = Tmp::new("board-gap");
    let root = agy(&tmp);
    let dir = swarm_dir(&root, COORD);
    put_json(&dir.join("members.json"), json!({"members": {}}));
    let lines = [json!({"seq": 5, "agent": "b", "text": "later"}), json!({"seq": 2, "agent": "a", "text": "first"})];
    put(&dir.join("board.jsonl"), &lines.map(|l| l.to_string()).join("\n"));
    let doc = open(&dir.join("board.jsonl")).unwrap();
    let turns: Vec<(usize, String, String)> = doc.turns.iter().map(|t| (t.n, t.addr(), t.prose())).collect();
    assert_eq!(turns, [(1, "1".to_string(), "a: first".to_string()), (2, "2".to_string(), "b: later".to_string())]);
    assert!(doc.origin.meta["warning"].as_str().unwrap().contains("seq is not 1..N"));
    assert_eq!(doc.title, "Audit the KB");
}

#[test]
fn a_board_outside_a_swarm_dir_is_an_error() {
    let tmp = Tmp::new("board-stray");
    let stray = tmp.0.join("board.jsonl");
    put(&stray, "");
    assert!(open(&stray).unwrap_err().to_string().contains("is not in a swarm dir"));
}
