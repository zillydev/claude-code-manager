//! OpenCode sessions through the store, from crates/core's recorded databases and conversations its test kit writes: rows,
//! transcripts and their pictures, find, and a tail that equals a fresh render after every commit. Nothing runs `opencode`.

use std::sync::Arc;
use std::sync::mpsc::channel;

use base64::Engine;
use ccm_core::store::Generating::{self, Draw, Leave};
use ccm_core::store::{DiscoverCache, External, Follower, NATIVE, OpenCache, Roots, SearchRequest, SessionFile, Store, Tail, tool_summary};
use ccm_domain::backend::transcript::{Block, Transcript, Turn, TurnKind};
use ccm_domain::{Provider, appearance};
use claude_code_manager_core::store::opencode::testkit::{FIXTURES, Store as Db, done, sql};
use claude_code_manager_core::store::opencode::{Locator, sessions};
use serde_json::json;

use super::{row, rows};
use crate::{NEVER, sid};

const TALK: &str = "ses_0d43eb1c2ffeAbCdEfGhIjKlMn";
const OTHER: &str = "ses_0d43eb1c1ffeZyXwVuTsRqPoNm";
const AT: i64 = 1_798_452_727_000;

fn reading(db: &Db) -> Store {
    Store::new(Roots { opencode: Some(db.home.clone()), ..Roots::default() }, DiscoverCache::in_memory())
}

fn file(session: &Locator) -> SessionFile {
    SessionFile { id: sid(&session.id), provider: Provider::OpenCode, path: session.path(), project: "app".to_owned() }
}

fn open(store: &Store, session: &Locator, generating: Generating) -> (Transcript, Tail) {
    let opened = store.open(&file(session), None, generating).unwrap_or_else(|e| panic!("{}: {e}", session.id));
    (opened.transcript, opened.tail.unwrap_or_else(|| panic!("a tail")))
}

/// Steps `tail` and folds its delta into `view`, as a window does; whether there was one.
fn step(view: &mut Transcript, tail: &mut Tail, generating: Generating) -> bool {
    let delta = tail.step(generating).unwrap_or_else(|e| panic!("step: {e}"));
    delta.map(|d| view.apply(d)).is_some()
}

fn blocks(turn: &Turn) -> &[Block] {
    if let TurnKind::Assistant { blocks, .. } = &turn.kind { blocks } else { &[] }
}

/// What each prompt and reply says, and the name of each call.
fn said(transcript: &Transcript) -> Vec<&str> {
    let mut out = Vec::new();
    for turn in &transcript.turns {
        if let TurnKind::User { text, .. } = &turn.kind {
            out.push(text.as_str());
        }
        out.extend(blocks(turn).iter().filter_map(|b| match b {
            Block::Text { text } => Some(text.as_str()),
            Block::ToolCall { name, .. } => Some(name.as_str()),
            _ => None,
        }));
    }
    out
}

/// Runs `sql` over the rows of `params`; it must change one.
fn commit(db: &Db, sql: &str, params: &[&str]) {
    let changed = db.writer.execute(sql, rusqlite::params_from_iter(params));
    assert_eq!(changed.unwrap_or_else(|e| panic!("{sql}: {e}")), 1, "{sql}");
}

/// OpenCode numbers every change it stores.
const MOVED: &str = "update event_sequence set seq = seq + 1 where aggregate_id = ?1";
/// A change to a session's first prompt, which OpenCode never makes: only a new read of the session shows it.
const EDITED: &str = "update session_message set data = json_set(data, '$.text', ?2)
    where id = (select id from session_message where session_id = ?1 and type = 'user' order by seq limit 1)";

#[test]
fn sessions_are_listed_under_opencodes_ids_and_run_while_the_service_lives() {
    let db = Db::of(&["multi", "running_tool"]);
    let store = reading(&db);
    let running = db.titled("Stopped mid-tool");
    let listed = rows(&store);
    assert_eq!(listed.len(), sessions(&db.home.db).len());
    assert!(listed.iter().all(|r| r.provider == Provider::OpenCode), "{listed:#?}");
    assert_eq!(SessionFile::from(row(&listed, &running.id)), SessionFile { project: "project".to_owned(), ..file(&running) });

    let doing = || {
        let found = store.activity().into_iter().find(|a| a.session == sid(&running.id));
        found.map(|a| (a.awaiting_input, a.external))
    };
    assert_eq!(doing(), Some((false, None)), "a turn is open and nothing runs it");
    db.serve();
    assert_eq!(doing(), Some((false, Some(External::Running))));

    let before = store.signature();
    commit(&db, MOVED, &[&running.id]);
    assert_ne!(store.signature(), before, "a change to it is listed");
}

/// Every picture of `db`'s one session about pictures, in the prompts and in what the calls returned.
fn pictures(db: &Db) -> Vec<String> {
    let (transcript, _) = open(&reading(db), &db.titled("Pictures"), Draw);
    let mut out = Vec::new();
    for turn in &transcript.turns {
        if let TurnKind::User { images, .. } = &turn.kind {
            out.extend(images.iter().map(|i| i.base64.clone()));
        }
        for block in blocks(turn) {
            if let Block::ToolCall { result: Some(result), .. } = block {
                out.extend(result.images.iter().map(|i| i.base64.clone()));
            }
        }
    }
    out
}

#[test]
fn a_transcript_shows_the_pictures_in_its_rows_and_in_opencodes_folder() {
    let db = Db::of(&["media"]);
    let inline = pictures(&db);
    assert!(inline.len() == 3 && inline.iter().all(|i| i.starts_with("iVBOR")), "two prompts' and a call's: {inline:?}");

    let beside = Db::of(&["media_blob"]);
    assert_eq!(pictures(&beside), Vec::<String>::new(), "this home lacks the files");
    let rows = sql("media_blob");
    let name = rows.split("media:").nth(1).map_or("", |rest| &rest[..64]);
    let folder = beside.home.data.join("blobs");
    std::fs::create_dir(&folder).unwrap_or_else(|e| panic!("{e}"));
    let png = base64::engine::general_purpose::STANDARD.decode(&inline[0]).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(folder.join(name), png).unwrap_or_else(|e| panic!("{e}"));
    let found = pictures(&beside);
    assert!(!found.is_empty() && found.iter().all(|i| *i == inline[0]), "{found:?}");

    let nowhere = Store::new(Roots::default(), DiscoverCache::in_memory()).open(&file(&db.titled("Pictures")), None, Draw);
    assert_eq!(nowhere.map(|o| o.transcript), Err("no OpenCode root is configured".to_owned()));
}

/// Writes session `id` of the recording attached as `full` into `db` as OpenCode does, a commit at a time: a reply's row
/// before its blocks, a block before its text, a call before its result; then the session's name and its staged revert.
fn replay(db: &Db, id: &str, mut committed: impl FnMut()) {
    const WHOLE: &str = "insert into session_message select * from full.session_message where id = ?1";
    const BEGUN: &str = "insert into session_message select id, session_id, type, seq, time_created, time_updated,
        json_remove(data, '$.time.completed', '$.error', '$.finish', '$.tokens', '$.content') from full.session_message where id = ?1";
    const ENDED: &str = "update session_message set data = (select f.data from full.session_message f where f.id = ?1) where id = ?1";
    const CALLED: &str = "insert into session_part select message_id, session_id, ordinal, type, call_id, time_created, time_updated,
        iif(type = 'tool', json_set(data, '$.state', json_object('status', 'running', 'input', json_extract(data, '$.state.input'))),
            json_set(data, '$.text', '')) from full.session_part where message_id = ?1 and ordinal = ?2";
    const RETURNED: &str =
        "update session_part set data = (select f.data from full.session_part f where f.message_id = ?1 and f.ordinal = ?2)
        where message_id = ?1 and ordinal = ?2";
    const NAMED: &str =
        "update session_v2 set (title, revert) = (select f.title, f.revert from full.session_v2 f where f.id = ?1) where id = ?1";
    let of = |sql: &str, of: &str| -> Vec<(String, String)> {
        let mut found = db.writer.prepare(sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
        let found = found.query_map([of], |r| Ok((r.get(0)?, r.get(1)?))).unwrap_or_else(|e| panic!("{sql}: {e}"));
        found.map(|r| r.unwrap_or_else(|e| panic!("{sql}: {e}"))).collect()
    };
    let mut commit = |sql: &str, params: &[&str]| {
        commit(db, sql, params);
        commit(db, MOVED, &[id]);
        committed();
    };
    for (message, kind) in of("select id, type from full.session_message where session_id = ?1 order by seq", id) {
        if kind != "assistant" {
            commit(WHOLE, &[&message]);
            continue;
        }
        commit(BEGUN, &[&message]);
        for (ordinal, _) in of("select ordinal || '', type from full.session_part where message_id = ?1 order by ordinal", &message) {
            commit(CALLED, &[&message, &ordinal]);
            commit(RETURNED, &[&message, &ordinal]);
        }
        commit(ENDED, &[&message]);
    }
    commit(NAMED, &[id]);
}

/// One window on a session: how many commits it reads at once, and what each read does with a running call.
struct Window {
    every: usize,
    generating: fn(usize) -> Generating,
    view: Transcript,
    tail: Tail,
}

#[test]
fn a_tail_equals_a_fresh_render_after_every_commit_of_every_recording() {
    for name in FIXTURES {
        let (db, full) = (Db::of(&[]), Db::of(&[name]));
        begin(&db, &full);
        let store = reading(&db);
        for session in sessions(&full.home.db) {
            let session = db.session(&session.id);
            let window = |every, generating: fn(usize) -> Generating| {
                let (view, tail) = open(&store, &session, generating(0));
                Window { every, generating, view, tail }
            };
            // One looks on; the other draws the running calls from its own stream, but for every third read.
            let mut windows = [window(2, |_| Draw), window(1, |n| if n % 3 == 0 { Draw } else { Leave })];
            let mut n = 0;
            replay(&db, &session.id, || {
                n += 1;
                for w in windows.iter_mut().filter(|w| n % w.every == 0) {
                    let generating = (w.generating)(n);
                    step(&mut w.view, &mut w.tail, generating);
                    let (fresh, _) = open(&store, &session, generating);
                    assert_eq!(w.view, fresh, "{name} {}: commit {n}, reading every {}", session.id, w.every);
                }
            });
            let (recorded, _) = open(&reading(&full), &full.session(&session.id), Draw);
            for w in &mut windows {
                step(&mut w.view, &mut w.tail, Draw);
                assert_eq!(w.view, recorded, "{name} {}: the recording was not written whole", session.id);
            }
            for block in recorded.turns.iter().flat_map(blocks) {
                if let Block::ToolCall { name: tool, input_json, summary, .. } = block {
                    assert_eq!(*summary, tool_summary(tool, input_json), "{name}: a live call's header is not its row's");
                }
            }
        }
    }
}

/// Attaches `full` to `db` and copies its sessions' own rows, unnamed and with nothing said in them yet.
fn begin(db: &Db, full: &Db) {
    let path = full.home.db.display().to_string();
    db.writer.execute("attach database ?1 as full", [path]).unwrap_or_else(|e| panic!("{e}"));
    let copied = db.writer.execute_batch(
        "pragma main.synchronous = off;
        insert into project select * from full.project;
        insert into session_v2 select * from full.session_v2;
        update session_v2 set title = null, revert = null;
        insert into event_sequence (aggregate_id, seq) select id, 0 from session_v2;",
    );
    copied.unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_tail_renders_again_only_once_its_session_moved_or_the_stream_took_over() {
    let db = Db::of(&["running_tool"]);
    let store = reading(&db);
    let session = db.titled("Stopped mid-tool");
    let (mut view, mut tail) = open(&store, &session, Draw);
    assert!(!step(&mut view, &mut tail, Draw));
    let running = said(&view).len();

    commit(&db, EDITED, &[&session.id, "edited"]);
    assert!(!step(&mut view, &mut tail, Draw), "nothing OpenCode stored moved");
    commit(&db, MOVED, &[&session.id]);
    // A read that fails is made again at the next look, though nothing moved since.
    db.writer.execute_batch("alter table session_part rename to away").unwrap_or_else(|e| panic!("{e}"));
    assert!(tail.step(Draw).is_err());
    db.writer.execute_batch("alter table away rename to session_part").unwrap_or_else(|e| panic!("{e}"));
    assert!(step(&mut view, &mut tail, Draw));
    assert_eq!(said(&view)[0], "edited");
    commit(&db, EDITED, &[&session.id, "edited again"]);
    assert!(!step(&mut view, &mut tail, Draw));

    assert!(step(&mut view, &mut tail, Leave), "the window draws the running call from its own stream now");
    assert_eq!(said(&view).len(), running - 1);
    assert!(step(&mut view, &mut tail, Draw));
    assert_eq!(said(&view).len(), running);
}

/// A fork's own figures leave out what it copied, so taking back a copied turn can move nothing but the turns.
#[test]
fn a_revert_that_moves_no_figure_still_shortens_the_view() {
    let db = Db::of(&[]);
    let mut talk = db.begin(TALK, "/work/app", AT);
    talk.user("go on").reply("First.", &[]).idle("succeeded").user("go on");
    let second = talk.newest("user");
    talk.reply("Second.", &[]).idle("succeeded").rename("Talk");
    let fork = talk.fork(OTHER, None).session;
    let store = reading(&db);
    let (mut view, mut tail) = open(&store, &fork, Draw);
    assert_eq!(said(&view), ["go on", "First.", "go on", "Second."]);

    const COPY: &str = "update session_v2 set revert = (select json_object('messageID', c.id) from session_message c
        join session_message p on p.seq = c.seq where p.id = ?2 and c.session_id = ?1) where id = ?1";
    commit(&db, COPY, &[&fork.id, &second]);
    commit(&db, MOVED, &[&fork.id]);
    assert!(step(&mut view, &mut tail, Draw), "the view keeps two turns the session lost");
    assert_eq!(said(&view), ["go on", "First."]);
    assert_eq!(view, open(&store, &fork, Draw).0);
}

/// A goal's next round begins with a message for the model alone, so its reply carries on the last round's.
#[test]
fn a_reply_carried_on_by_the_next_turn_keeps_what_its_calls_added_to_the_context() {
    let db = Db::of(&[]);
    let mut talk = db.begin(TALK, "/work/app", AT);
    talk.user("go").reply("", &[("shell", json!({ "command": "make" }), done("built", json!({ "exit": 0 })))]).reply("Built.", &[]);
    const FILLED: &str = "update session_message set data = json_set(data, '$.tokens.input', 500) where id = ?1";
    commit(&db, FILLED, &[&talk.newest("assistant")]);
    talk.idle("succeeded").user("");
    const HIDDEN: &str = "update session_message set type = 'synthetic', data = json_set(data, '$.text', 'Go on.') where id = ?1";
    commit(&db, HIDDEN, &[&talk.newest("user")]);
    talk.reply("Tested.", &[]).idle("succeeded");
    let (view, _) = open(&reading(&db), &db.session(TALK), Draw);
    assert_eq!((view.turns.len(), said(&view)), (2, vec!["go", "shell", "Built.", "Tested."]));
    let Some(Block::ToolCall { context_tokens, .. }) = blocks(&view.turns[1]).first() else { panic!("{view:#?}") };
    assert_eq!(context_tokens.map(|t| t.tokens), Some(400));
}

/// Its live block, begun and then cut, has to go though no row takes its place.
#[test]
fn a_reply_cut_before_it_said_anything_draws_no_row_and_keeps_its_blocks_id() {
    let db = Db::of(&["running_text"]);
    let session = db.titled("Stopped mid-text");
    let store = reading(&db);
    let (before, _) = open(&store, &session, Draw);
    const CUT: &str = "update session_message set data = json_set(data, '$.time.completed', 1)
        where id = (select id from session_message where session_id = ?1 order by seq desc limit 1) and type = 'assistant'";
    commit(&db, CUT, &[&session.id]);
    const EMPTY: &str = "update session_part set data = '{\"type\":\"text\",\"text\":\"\"}' where session_id = ?1 and rowid =
        (select max(rowid) from session_part where session_id = ?1)";
    commit(&db, EMPTY, &[&session.id]);
    let (cut, _) = open(&store, &session, Draw);
    let [kept @ .., last] = cut.turns.as_slice() else { panic!("{cut:#?}") };
    assert_eq!(kept, before.turns);
    assert_eq!((last.uuids.len(), blocks(last)), (2, &[][..]));
    assert!(!appearance::default_mode().turn_draws(last, |_| false));
}

#[test]
fn a_cached_render_is_its_own_sessions_until_that_session_moves() {
    let db = Db::of(&[]);
    for (id, prompt) in [(TALK, "one"), (OTHER, "two")] {
        db.begin(id, "/work/app", AT).user(prompt).reply("Done.", &[]).idle("succeeded");
    }
    let store = reading(&db).with_open_cache(Arc::new(OpenCache::new()));
    let first = |id: &str| said(&open(&store, &db.session(id), Draw).0)[0].to_owned();
    assert_eq!([first(TALK), first(OTHER)], ["one", "two"], "two sessions of one file");
    for id in [TALK, OTHER] {
        commit(&db, EDITED, &[id, "edited"]);
    }
    assert_eq!([first(TALK), first(OTHER)], ["one", "two"], "read once");
    commit(&db, MOVED, &[TALK]);
    assert_eq!([first(TALK), first(OTHER)], ["edited", "two"]);
}

/// OpenCode holds its database open, and macOS reports no write to a file until it is closed.
#[test]
fn a_follower_delivers_what_opencode_commits_through_a_connection_it_keeps() {
    let db = Db::of(&[]);
    db.begin(TALK, "/work/app", AT).user("hi").reply("Hello.", &[]).idle("succeeded");
    let (mut view, tail) = open(&reading(&db), &db.session(TALK), Draw);
    let (tx, rx) = channel();
    let follower = Follower::start(tail, || Draw, move |d| tx.send(d).is_ok()).unwrap_or_else(|e| panic!("follow: {e}"));
    for prompt in ["again", "and again"] {
        db.talk(TALK).user(prompt);
        while said(&view).last() != Some(&prompt) {
            view.apply(rx.recv_timeout(NEVER).unwrap_or_else(|e| panic!("{prompt}: {e}")));
        }
    }
    drop(follower);
}

#[test]
fn find_previews_and_titles_read_a_session_and_its_copies_and_removal_are_opencodes_own() {
    let db = Db::of(&[]);
    db.begin(TALK, "/work/app", AT).user("Where is the needle?").reply("In the haystack.", &[]).idle("succeeded");
    db.begin(OTHER, "/work/app", AT).user("Unrelated").reply("Yes.", &[]).idle("succeeded");
    let store = reading(&db);
    let (target, listed) = (file(&db.session(TALK)), rows(&store));
    let find = |text: &str| store.search(&listed, &SearchRequest { query: text.to_owned(), text: text.to_owned(), ..Default::default() });
    let hits = find("HAYSTACK").hits;
    let [hit] = hits.as_slice() else { panic!("{hits:#?}") };
    let (transcript, _) = open(&store, &db.session(TALK), Draw);
    assert_eq!((hit.session.as_str(), &hit.message_uuid), (TALK, &transcript.turns[1].uuid));
    let found = store.previews(&target, std::slice::from_ref(&hit.message_uuid));
    assert_eq!(found.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["In the haystack."]);
    let slice = store.title_slicer().slice(&target, None).unwrap_or_else(|e| panic!("{e}"));
    assert!(slice.is_some_and(|s| s.contains("Where is the needle?")));

    assert_eq!(store.fork(&target, &hit.message_uuid), Err(NATIVE.to_owned()));
    assert_eq!(store.delete(std::slice::from_ref(&target)).refused, [(target.id.clone(), NATIVE.to_owned())]);
    assert_eq!(rows(&store).len(), 2);
}
