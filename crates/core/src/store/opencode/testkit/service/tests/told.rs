//! What a playing tells and stores, and when.

use super::*;

#[test]
fn a_recording_is_heard_whole_under_the_names_the_client_gives() {
    for name in ["turns", "dropped"] {
        let (dir, records) = (TempDir::new().unwrap(), records(&trace(name)));
        let service = FakeService::play(&trace(name), dir.path()).unwrap();
        let mut client = Client { names: others(&records), ..Client::of(dir.path()) };
        client.names.push((HOME.to_owned(), dir.path().display().to_string()));
        client.follow(&records);
        let mut found = Tape::default();
        found.look(&client.home.db).unwrap();
        let own: Vec<Value> = records.iter().map(|record| client.own(record)).collect();
        assert_eq!(stored(&found.records), stored(&own), "{name}");
        assert_eq!(service.verdict(), Ok(()), "{name}");
    }
}

/// A window reads a session again only when its number moved, so the two are one transaction.
#[test]
fn a_row_is_stored_before_its_event_and_moves_its_sessions_number() {
    let [project, session] = rows(json!({ "title": "[1]", "time_busy": 5 }));
    let event = |seq: i64| json!({ "dir": "event", "event": { "type": "x", "durable": { "aggregateID": SESSION, "seq": seq } } });
    let changed = json!({ "dir": "row", "table": "session_v2", "row": { "id": SESSION, "time_busy": null } });
    let gone = json!({ "dir": "row", "table": "session_message", "gone": { "id": "msg_1", "session_id": SESSION } });
    let recorded = [up(), project, session, user("msg_1", 4), event(6), changed, event(6), gone, said("y")];
    let (_dir, service, mut client) = playing(&recorded);
    let [second, third] = [service.hold("x"), service.hold("\"y\"")];
    client.open();
    second.reached();
    assert_eq!((seq(&client.home), count(&client.home, "select count(*) from session_v2")), (None, 0), "the rows wait with their event");
    drop(second);
    let mut stream = client.streams.remove(0);
    stream.next().unwrap();
    assert!(seq(&client.home) >= Some(6), "the event's own number");
    assert_eq!(count(&client.home, "select count(*) from session_v2 where title = '[1]'"), 1);
    stream.next().unwrap();
    assert_eq!(seq(&client.home), Some(7), "it moves with each change");
    assert_eq!(count(&client.home, "select count(*) from session_v2 where time_busy is null and title = '[1]'"), 1, "the rest stays");
    third.reached();
    drop(third);
    stream.next().unwrap();
    assert_eq!((seq(&client.home), count(&client.home, "select count(*) from session_message")), (Some(8), 0));
    let wal = std::fs::metadata(client.home.data.join("opencode.db-wal"));
    assert!(wal.is_ok_and(|wal| wal.len() > 0), "a service that is up keeps its database open");
    assert_eq!(service.verdict(), Ok(()));
}

#[test]
fn a_row_before_an_answer_gives_its_session_the_number_it_has() {
    let [project, session] = rows(json!({}));
    let (_dir, service, client) = playing(&[req(1, "GET", "/api/model", Value::Null), project, session, user("msg_1", 4), res(1, Value::Null)]);
    client.get("/api/model");
    assert_eq!(seq(&client.home), Some(4));
    assert_eq!(service.verdict(), Ok(()));
}

#[test]
fn a_row_whose_sessions_number_cannot_move_is_not_stored() {
    let [project, session] = rows(json!({}));
    let dir = TempDir::new().unwrap();
    let store = Store::at(dir.path());
    let refuse = "create trigger t before insert on event_sequence begin select raise(abort, 'not today'); end";
    store.writer.execute_batch(refuse).unwrap();
    let rows = [project, session];
    let at_first = FakeService::play(&write(&dir, &rows), dir.path());
    assert!(at_first.err().unwrap().to_string().contains("not today"));
    let mut client = Client::of(dir.path());
    let service = FakeService::play(&write(&dir, &[&[up()][..], &rows].concat()), dir.path()).unwrap();
    client.open();
    assert!(service.verdict().unwrap_err().contains("not today"));
    assert_eq!(count(&store.home, "select count(*) from session_v2"), 0);
}

#[test]
fn a_held_event_waits_and_what_came_before_it_is_heard() {
    let (_dir, service, mut client) = playing(&[up(), said("server.connected"), said("one"), said("two"), said("three")]);
    let hold = service.hold("two");
    client.open();
    hold.reached();
    let heard = client.streams.remove(0).kinds();
    assert_eq!(heard.recv().unwrap(), "one", "each stream is greeted once");
    assert!(heard.recv_timeout(SOON).is_err(), "the event is held");
    drop(hold);
    assert_eq!([heard.recv().unwrap(), heard.recv().unwrap()], [json!("two"), json!("three")]);
    let missed = catch_unwind(AssertUnwindSafe(|| service.hold("two")));
    assert!(missed.is_err(), "an event that is past, or misspelt, would never be reached");
    assert_eq!(service.verdict(), Ok(()));
}

/// They go by two connections, so an event could overtake an answer that was recorded before it.
#[test]
fn an_event_waits_until_the_answer_before_it_was_read() {
    let (_dir, service, mut client) = playing(&[up(), req(1, "GET", "/api/model", Value::Null), res(1, json!([])), said("next")]);
    client.open();
    let answer = client.call_as(&client.service().password.unwrap(), "GET", "/api/model", b"").unwrap();
    let heard = client.streams.remove(0).kinds();
    assert!(heard.recv_timeout(SOON).is_err());
    drop(answer);
    assert_eq!(heard.recv().unwrap(), "next");
    assert_eq!(service.verdict(), Ok(()));
}

#[test]
fn a_call_goes_on_while_the_streams_end_unless_nothing_ever_answered_it() {
    let ask = |n| req(n, "GET", "/api/model", Value::Null);
    let [eof, again] = [json!({ "dir": "eof" }), json!({ "dir": "up", "run": 1 })];
    let (_dir, service, mut client) = playing(&[up(), ask(1), eof.clone(), res(1, json!("late")), again.clone()]);
    client.open();
    assert_eq!(client.get("/api/model").1, "late");
    client.open();
    assert_eq!(service.verdict(), Ok(()));

    let (_dir, service, mut client) = playing(&[up(), ask(1), eof, again]);
    client.open();
    let began = Instant::now();
    assert!(client.call("GET", "/api/model", &Value::Null).is_err(), "the connection just ends");
    assert!(began.elapsed() < Duration::from_secs(20), "with the streams");
    client.open();
    assert_eq!(service.verdict(), Ok(()));
}

/// ccm holds them against its own clock and against when the programs of today started.
#[test]
fn the_times_of_a_recording_are_those_of_its_playing() {
    const BEGAN: i64 = 1_700_000_000_000;
    let event = |ms: i64, kind: &str, more: Value| json!({ "t": BEGAN + ms, "dir": "event", "event": { "type": kind, "created": BEGAN + ms, "more": more } });
    let [mut project, mut session] = rows(json!({ "time_busy": BEGAN - 60_000 }));
    project["t"] = json!(BEGAN);
    session["t"] = json!(BEGAN);
    let ask = |n| json!({ "t": BEGAN + 210, "dir": "req", "n": n, "method": "GET", "path": "/api/x" });
    let answer = |n, body: Value| json!({ "t": BEGAN + 230, "dir": "res", "n": n, "status": 200, "body": body });
    let busy = json!({ "t": BEGAN + 230, "dir": "row", "table": "session_v2", "row": { "id": SESSION, "time_busy": BEGAN + 220 } });
    let recorded = [
        project,
        session,
        json!({ "t": BEGAN + 1, "dir": "up", "run": 1 }),
        event(100, "a", json!({ "seq": 7, "text": BEGAN.to_string() })),
        event(200, "b", json!([BEGAN + 190])),
        ask(1),
        busy,
        answer(1, json!(BEGAN + 100)),
        ask(2),
        answer(2, json!([BEGAN + 220, BEGAN + 225])),
    ];
    let before = times::now_ms();
    let (_dir, service, mut client) = playing(&recorded);
    let after = times::now_ms();
    let hold = service.hold("\"b\"");
    let stored = |client: &Client| count(&client.home, "select time_busy from session_v2");
    let began = stored(&client) + 60_000;
    assert!((before..=after).contains(&began), "older than the recording by as much as it was");
    client.open();
    let first = client.streams[0].next().unwrap();
    let told_first = first["created"].as_i64().unwrap();
    assert!((began + 100..=times::now_ms().max(began + 100)).contains(&told_first), "when it was recorded, or now where that is over");
    assert_eq!(first, json!({ "type": "a", "created": told_first, "more": { "seq": 7, "text": BEGAN.to_string() } }));
    let late = || {
        thread::sleep(SOON);
        times::now_ms()
    };
    let let_go = late();
    drop(hold);
    let second = client.streams[0].next().unwrap();
    let created = second["created"].as_i64().unwrap();
    assert!(created - 10 >= let_go, "what the playing is late with was not over before");
    assert_eq!(second["more"], json!([created - 10]), "and lasts as long as it did");
    let asked = late();
    let (_, told) = client.get("/api/x");
    let busy = stored(&client);
    assert!(busy >= asked, "nor was what a row says");
    assert_eq!(told, told_first, "one told is not told otherwise");
    let asked = late();
    let (_, told) = client.get("/api/x");
    assert!(told[0] == busy && told[1].as_i64() >= Some(asked), "nor what an answer says: {told}");
    assert_eq!(service.verdict(), Ok(()));
}

/// A test that goes on with a stored session reads it before ccm asks the service anything.
#[test]
fn what_was_stored_when_the_recording_began_is_there_before_a_client_is() {
    let [project, session] = rows(json!({ "title": "one" }));
    let moved = json!({ "dir": "row", "table": "session_v2", "row": { "id": SESSION, "title": "two" } });
    let list = |folder: &Path| format!("/api/agent?location[directory]={}", folder.display().to_string().replace('/', "%2F"));
    let mut own = project.clone();
    (own["row"]["id"], own["row"]["worktree"]) = (json!("q"), json!("/sandbox/oc/data/worktree/w"));
    let recorded = [project, own, session, user("msg_1", 4), up(), req(1, "GET", &list(Path::new(FOLDER)), Value::Null), moved, res(1, Value::Null)];
    let (dir, service, mut client) = playing(&recorded);
    assert_eq!(seq(&client.home), Some(4));
    let work = dir.path().join("work");
    let there = format!("select count(*) from session_v2 where title = 'one' and directory = '{}'", work.display());
    assert_eq!(count(&client.home, &there), 1);
    assert!(work.is_dir());
    let own = format!("select count(*) from project where worktree = '{}'", client.home.data.with_file_name("worktree/w").display());
    assert_eq!(count(&client.home, &own), 1, "one of the service's own is in its home");
    client.open();
    assert_eq!(client.get(&list(&work)).0, 200);
    assert_eq!(seq(&client.home), Some(5), "stored once, then moved");
    assert_eq!(service.verdict(), Ok(()));
}

/// A crash leaves a state file that names no process, a stop none, and only `opencode service start` ends either.
#[test]
fn a_recorded_crash_or_stop_lasts_until_the_next_run_is_started() {
    for stopped in [false, true] {
        let eof = json!({ "dir": "eof", "stopped": stopped });
        let (_dir, service, mut client) = playing(&[up(), said("one"), eof, json!({ "dir": "up", "run": 2 }), said("again")]);
        let (first, hold) = (client.service(), service.hold_end());
        client.open();
        let mut stream = client.streams.remove(0);
        assert_eq!(stream.next().unwrap()["type"], "one");
        hold.reached();
        assert!(client.service() == first && !next_state_file(&client.home).exists(), "it runs as long as that is held");
        drop(hold);
        assert_eq!(stream.next(), None);
        assert!(registered(&client.home).unwrap().is_none());
        assert_eq!(state_file(&client.home).exists(), !stopped);
        let to = first.url.strip_prefix("http://").unwrap().parse().unwrap();
        let password = STANDARD.encode(format!("opencode:{}", first.password.as_ref().unwrap()));
        let info = || http::ask(to, &format!("Basic {password}"), "GET", "/api/info", b"");
        assert!(info().is_err(), "it answers nobody");
        client.open();
        let second = client.service();
        assert_ne!(second.id, first.id);
        assert!((&second.url, &second.password, second.pid) == (&first.url, &first.password, first.pid));
        assert_eq!(info().unwrap().status, 200);
        assert_eq!(client.streams[0].next().unwrap()["type"], "again");
        assert!(catch_unwind(AssertUnwindSafe(|| service.hold_end())).is_err(), "no other is to come");
        assert_eq!(service.verdict(), Ok(()));
    }
}

#[test]
fn a_recorded_drop_leaves_the_service_as_it_is() {
    let (_dir, service, mut client) = playing(&[up(), json!({ "dir": "eof" }), up(), said("again")]);
    let first = client.service();
    client.open();
    assert_eq!(client.streams.remove(0).next(), None);
    assert!(client.service() == first);
    client.open();
    assert_eq!(client.streams[0].next().unwrap()["type"], "again");
    assert_eq!(service.verdict(), Ok(()));
}

/// What ccm asks after one is in no recording that has none.
#[test]
fn a_drop_or_a_restart_of_a_tests_own_is_refused_where_a_recording_plays() {
    let (_dir, service, mut client) = playing(&[up(), said("one")]);
    client.open();
    for act in [FakeService::drop_streams, FakeService::restart] {
        let refused = catch_unwind(AssertUnwindSafe(|| act(&service))).unwrap_err();
        assert!(refused.downcast_ref::<&str>().is_some_and(|why| why.contains("through a tee")));
    }
    assert_eq!(client.streams[0].next().unwrap()["type"], "one");
    assert_eq!(service.verdict(), Ok(()));
}

#[test]
fn a_stopped_service_leaves_no_state_file_and_answers_nobody() {
    let model = [req(1, "GET", "/api/model", Value::Null), res(1, Value::Null)];
    let recorded = [&[up(), said("one")][..], &model].concat();
    for stops_itself in [false, true] {
        let mut recorded = recorded.clone();
        if stops_itself {
            recorded.insert(2, json!({ "dir": "eof", "stopped": true }));
        }
        let (_dir, service, mut client) = playing(&recorded);
        let to = client.service().url.strip_prefix("http://").unwrap().parse().unwrap();
        client.open();
        let mut stream = client.streams.remove(0);
        assert_eq!(stream.next().unwrap()["type"], "one");
        if !stops_itself {
            service.stop();
        }
        assert_eq!(stream.next(), None);
        assert!(registered(&client.home).unwrap().is_none());
        assert!(http::ask(to, "Basic x", "GET", "/api/info", b"").is_err());
        assert_eq!(service.verdict(), Ok(()), "nothing more was to come");
    }
}
