//! The conversations the test kit writes row by row, against the ones OpenCode recorded.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::draw::draw;
use super::*;
use crate::store::opencode::testkit::{done, failed};

/// The path of every field in `value`; what a tool takes and reports is its own.
fn fields(value: &Value, at: &str, out: &mut BTreeSet<String>) {
    for (key, value) in value.as_object().into_iter().flatten() {
        let path = format!("{at}.{key}");
        if ![".state.input", ".state.metadata"].contains(&path.as_str()) {
            fields(value, &path, out);
        }
        out.insert(path);
    }
}

/// The fields each stored row holds, by the kind of row.
fn shapes(store: &Store) -> BTreeMap<String, Vec<BTreeSet<String>>> {
    let rows = "select type, data from session_message union all
        select 'part ' || type || coalesce(' ' || json_extract(data, '$.state.status'), ''), data from session_part";
    let mut out: BTreeMap<String, Vec<BTreeSet<String>>> = BTreeMap::new();
    let mut stored = store.writer.prepare(rows).unwrap();
    for row in stored.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).unwrap() {
        let (kind, data) = row.unwrap();
        let mut found = BTreeSet::new();
        fields(&serde_json::from_str(&data).unwrap(), "", &mut found);
        out.entry(kind).or_default().push(found);
    }
    out
}

const SPOKEN: &str = "ses_0d43eb1c2ffeAbCdEfGhIjKlMn";
const FORK: &str = "ses_0d43eb1c1ffeZyXwVuTsRqPoNm";

/// A conversation with a row of every kind the kit writes, and a fork of it that went on.
fn spoken() -> Store {
    let store = Store::of(&[]);
    let mut talk = store.begin(SPOKEN, "/work/app", 1_772_359_200_000);
    talk.skill("greet").user("go").reply("On it. ", &[
        ("shell", json!({ "command": "make" }), done("no rule", json!({ "exit": 2 }))),
        ("read", json!({ "path": "gone" }), failed("tool.execution", "File not found: gone")),
    ]);
    talk.spawn("ses_0d43eb1c0ffeQqQqQqQqQqQqQq", "look around").reply("Looked.", &[]).idle("succeeded");
    talk.reply("Done. ", &[]).idle("succeeded").compaction("manual", "Went.").idle("succeeded").user("again").stop().rename("Named");
    talk.fork(FORK, None).user("elsewhere").reply("Here. ", &[]).idle("succeeded");
    store
}

#[test]
fn a_written_row_holds_what_opencode_stores_and_nothing_else() {
    let recorded: Vec<_> = FIXTURES.iter().map(|name| shapes(&Store::of(&[name]))).collect();
    let written = shapes(&spoken());
    assert_eq!(written.len(), 9, "a kind of row the kit writes is not in the conversation: {:?}", written.keys());
    for (kind, rows) in written {
        let known: Vec<_> = recorded.iter().filter_map(|shapes| shapes.get(&kind)).flatten().collect();
        let any: BTreeSet<_> = known.iter().copied().flatten().cloned().collect();
        let always = known.iter().copied().cloned().reduce(|a, b| &a & &b).unwrap_or_else(|| panic!("nothing recorded is a {kind}"));
        for row in rows {
            assert_eq!(&row - &any, BTreeSet::new(), "{kind}: no recorded one holds this");
            assert_eq!(&always - &row, BTreeSet::new(), "{kind}: every recorded one holds this");
        }
    }
}

#[test]
fn a_written_conversation_and_its_fork_draw_as_recorded_ones_do() {
    let store = spoken();
    let drawn = |id: &str| draw(&read(&store.session(id)).unwrap());
    insta::assert_snapshot!(drawn(SPOKEN), @r#"
    command /greet
    user "go"
    stub/m high
      "On it. "
      shell(make) failed "no rule"
      read(gone) failed "File not found: gone"
      subagent(look around) ok "The subagent is working in the background (sessionID: ses_0d"…
      "Done. "
      ends
    command /compact
    --- after 2
    summary "Went."
    user "again"
    stopped
    "#);
    assert_eq!(drawn(FORK), format!("{}\nuser \"elsewhere\"\nstub/m high\n  \"Here. \"\n  ends", drawn(SPOKEN)));
    assert_eq!(descendants(&store.session(SPOKEN)).unwrap().len(), 1);
    assert_eq!(listing(&store.home.db).unwrap().iter().map(|l| l.stamps.len()).collect::<Vec<_>>(), [2, 1]);
}
