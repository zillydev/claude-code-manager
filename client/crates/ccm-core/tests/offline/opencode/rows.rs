//! The rows a recording left in the database, as the store reads them.

use std::collections::{BTreeMap, BTreeSet};

use ccm_core::store::{DiscoverCache, Generating, Roots, SessionFile, Store};
use ccm_domain::Provider;
use ccm_domain::backend::transcript::{Block, ToolResult, Turn, TurnKind};
use claude_code_manager_core::store::opencode::Locator;
use claude_code_manager_core::store::opencode::ids::part_uuid;
use claude_code_manager_core::store::opencode::testkit::Store as Database;
use rusqlite::types::Value as Column;
use serde_json::Value;

use crate::sid;

/// Whose it is that OpenCode's schema wants and no recording kept.
const REQUIRED: [(&str, &str); 2] = [("project_id", "prj"), ("slug", "slug")];

fn insert(database: &Database, row: &Value) {
    let table = row["table"].as_str().unwrap();
    let stored = |v: &Value| match v {
        Value::Null => Column::Null,
        Value::Number(n) => Column::Integer(n.as_i64().unwrap()),
        Value::String(s) => Column::Text(s.clone()),
        json => Column::Text(json.to_string()),
    };
    let own = row.as_object().unwrap().iter().filter(|(k, _)| *k != "table" && *k != "now").map(|(k, v)| (k.as_str(), stored(v)));
    let required = REQUIRED.iter().filter(|_| table == "session_v2").map(|(k, v)| (*k, Column::Text((*v).to_owned())));
    let (names, values): (Vec<&str>, Vec<Column>) = own.chain(required).unzip();
    let places = vec!["?"; names.len()].join(", ");
    let sql = format!("insert into {table} ({}) values ({places})", names.join(", "));
    database.writer.execute(&sql, rusqlite::params_from_iter(values)).unwrap_or_else(|e| panic!("{row}: {e}"));
}

/// The transcript of `session` in a database of exactly `rows`; none for one whose rows were not kept, as nothing ran there.
pub fn turns(rows: &[Value], session: &str, generating: Generating) -> Vec<Turn> {
    if !rows.iter().any(|r| r["table"] == "session_v2" && r["id"] == session) {
        return Vec::new();
    }
    let database = Database::of(&[]);
    // A recording kept no project.
    database.writer.execute_batch("pragma foreign_keys = off; begin").unwrap();
    let read = ["session_v2", "session_message", "session_part"];
    rows.iter().filter(|r| read.contains(&r["table"].as_str().unwrap())).for_each(|row| insert(&database, row));
    database.writer.execute_batch("commit").unwrap();
    let path = Locator { db: database.home.db.clone(), id: session.to_owned() }.path();
    let file = SessionFile { id: sid(session), provider: Provider::OpenCode, path, project: "work".to_owned() };
    let store = Store::new(Roots { opencode: Some(database.home.clone()), ..Roots::default() }, DiscoverCache::in_memory());
    store.open(&file, None, generating).unwrap_or_else(|e| panic!("{session}: {e}")).transcript.turns
}

/// A call as it is drawn: its name, its heading and its result, once it has one.
pub type Drawn = (String, String, Option<ToolResult>);

/// Each call `turns` draw, by its id.
pub fn calls(turns: &[Turn]) -> BTreeMap<String, Drawn> {
    let blocks = turns.iter().flat_map(|t| if let TurnKind::Assistant { blocks, .. } = &t.kind { blocks.as_slice() } else { &[] });
    let call = |b: &Block| match b {
        Block::ToolCall { id, name, summary, result, .. } => Some((id.clone(), (name.clone(), summary.clone(), result.clone()))),
        _ => None,
    };
    blocks.filter_map(call).collect()
}

/// The parts of `session` that still ran as the recording ended: those a transcript lists no id of.
pub fn running(rows: &[Value], session: &str, turns: &[Turn]) -> BTreeSet<String> {
    let listed: BTreeSet<&str> = turns.iter().flat_map(|t| &t.uuids).map(String::as_str).collect();
    let parts = rows.iter().filter(|r| r["table"] == "session_part" && r["session_id"] == session);
    parts.map(part_id).filter(|id| !listed.contains(id.as_str())).collect()
}

pub fn part_id(part: &Value) -> String {
    part_uuid(part["message_id"].as_str().unwrap(), usize::try_from(part["ordinal"].as_u64().unwrap()).unwrap()).to_string()
}

/// `rows` as they were once the call `part` had ended and nothing after it had begun.
pub fn at_call(rows: &[Value], part: &Value) -> Vec<Value> {
    let (session, message) = (&part["session_id"], &part["message_id"]);
    let reply = rows.iter().find(|r| r["table"] == "session_message" && r["id"] == *message).unwrap();
    let seq = |id: &Value| rows.iter().find(|r| r["table"] == "session_message" && r["id"] == *id).and_then(|r| r["seq"].as_i64());
    let (reply_seq, ordinal) = (reply["seq"].as_i64(), part["ordinal"].as_u64());
    let there = |r: &&Value| match r["table"].as_str() {
        _ if r["session_id"] != *session => r["table"] == "session_v2",
        Some("session_message") => r["seq"].as_i64() <= reply_seq,
        Some("session_part") if r["message_id"] == *message => r["ordinal"].as_u64() <= ordinal,
        Some("session_part") => seq(&r["message_id"]) < reply_seq,
        _ => true,
    };
    let mut rows: Vec<Value> = rows.iter().filter(there).cloned().collect();
    for row in rows.iter_mut().filter(|r| r["table"] == "session_message" && r["id"] == *message) {
        let data = row["data"].as_object_mut().unwrap();
        ["error", "finish", "rawFinish", "tokens"].iter().for_each(|k| drop(data.remove(*k)));
        data["time"].as_object_mut().unwrap().remove("completed");
    }
    rows
}

/// The text of each text and reasoning part, by its message and its place there.
pub fn texts(rows: &[Value]) -> BTreeMap<(String, u32), String> {
    let texts = rows.iter().filter(|r| r["table"] == "session_part" && r["type"] != "tool");
    let of = |r: &Value| {
        let place = u32::try_from(r["ordinal"].as_u64()?).ok()?;
        Some(((r["message_id"].as_str()?.to_owned(), place), r["data"]["text"].as_str()?.to_owned()))
    };
    texts.filter_map(of).collect()
}
