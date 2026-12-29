//! A tee in front of a service, which is a playing one or a stub: what it records, and as whom ccm knows it.

use super::*;
use crate::store::opencode::testkit::model;

/// A playing service as the real one, and a tee in front of it on a home that shares its database, both in `dir`.
fn teed(dir: &Path, trace: &Path) -> (FakeService, FakeService, Client) {
    let (real, front) = (dir.join("played"), dir.join("front"));
    let played = FakeService::play(trace, &real).unwrap();
    std::fs::create_dir(&front).unwrap();
    std::os::unix::fs::symlink(real.join("data"), front.join("data")).unwrap();
    let service = registered(&home(&real)).unwrap().unwrap();
    let to = service.url.strip_prefix("http://").unwrap().parse().unwrap();
    let authorization = format!("Basic {}", STANDARD.encode(format!("opencode:{}", service.password.unwrap())));
    let tee = FakeService::tee(to, &authorization, &front, &dir.join("out.jsonl")).unwrap();
    let client = Client::of(&front);
    (played, tee, client)
}

#[test]
fn a_tee_records_what_was_played_through_it() {
    let (recorded, began) = (records(&trace("turns")), times::now_ms());
    let dir = TempDir::new().unwrap();
    let (played, tee, mut client) = teed(dir.path(), &trace("turns"));
    // Where the session works on this machine, and what a login shell would add.
    let work = dir.path().join("a folder/work").display().to_string();
    client.names = vec![("%2Fsandbox%2Fwork".to_owned(), work.replace('/', "%2F").replace(' ', "%20")), ("/sandbox/work".to_owned(), work)];
    client.names.push(("\"variables\":{".to_owned(), "\"variables\":{\"VENDOR_KEY\":\"sk-secret\",".to_owned()));
    client.names.push((HOME.to_owned(), dir.path().join("played").display().to_string()));
    client.follow(&recorded);
    assert_eq!(played.verdict(), Ok(()));
    assert_eq!(tee.verdict(), Ok(()));
    let made = records(&dir.path().join("out.jsonl"));
    for dirs in [&["req", "res", "up"][..], &["event"]] {
        let (made, recorded): (Vec<Value>, Vec<Value>) = (of(&made, dirs).collect(), of(&recorded, dirs).collect());
        assert_eq!(made.len(), recorded.len(), "{dirs:?}");
        made.iter().zip(&recorded).for_each(|(made, recorded)| {
            // The playing one is no part of what the tee stands for.
            let made: Value = serde_json::from_str(&made.to_string().replace("/sandbox/played", HOME)).unwrap();
            assert_eq!(still(&made), still(recorded));
        });
    }
    assert_eq!(stored(&made), stored(&recorded));
    let text = std::fs::read_to_string(dir.path().join("out.jsonl")).unwrap();
    let noted: Vec<i64> = text.lines().map(|line| serde_json::from_str::<Value>(line).unwrap()["t"].as_i64().unwrap()).collect();
    assert!(noted.is_sorted() && noted[0] >= began && noted[noted.len() - 1] <= times::now_ms());
    // Each row is there when the client may look for it, and says no more than what is new.
    let place = |is: &dyn Fn(&Value) -> bool| made.iter().position(is).unwrap();
    let created = place(&|r| r["dir"] == "row" && r["table"] == "session_v2");
    assert!(created < place(&|r| r["dir"] == "res" && r["body"]["data"]["id"].as_str().is_some_and(|id| id.starts_with("ses_"))));
    assert!(place(&|r| r["row"]["type"] == "idle") < place(&|r| r["event"]["type"] == "session.execution.succeeded"));
    assert!(made[created + 1..].iter().any(|r| r["table"] == "session_v2" && r["row"]["directory"].is_null()));
}

#[test]
fn a_tee_records_rows_that_go_and_titles_as_they_are_and_only_what_was_heard() {
    let [project, session] = rows(json!({ "title": "[1]" }));
    let gone = json!({ "dir": "row", "table": "session_message", "gone": { "id": "msg_1", "session_id": SESSION } });
    let ask = |n| [req(n, "POST", "/api/x", Value::Null), res(n, Value::Null)];
    // Nothing is said before the client listens, which its first request shows.
    let heard = [project, session, user("msg_1", 1), said("heard")];
    let recorded = [&[up()][..], &ask(1), &heard, &ask(2), &[said("lost"), gone.clone()], &ask(3)].concat();
    let dir = TempDir::new().unwrap();
    let (played, tee, mut client) = teed(dir.path(), &write(&dir, &recorded));
    let (hold, lost) = (tee.hold("heard"), played.hold("lost"));
    let before = client.service();
    client.open();
    client.call("POST", "/api/x", &Value::Null).unwrap();
    hold.reached();
    let heard = client.streams.remove(0).kinds();
    assert!(heard.recv_timeout(SOON).is_err(), "a tee holds an event too");
    drop(hold);
    assert_eq!(heard.recv().unwrap(), "heard");
    tee.drop_streams();
    assert!(heard.recv().is_err(), "the stream ended");
    assert!(client.service() == before, "of the same run");
    client.call("POST", "/api/x", &Value::Null).unwrap();
    // The tee has looked at the rows by now, and only then does one go.
    drop(lost);
    client.call("POST", "/api/x", &Value::Null).unwrap();
    assert_eq!((played.verdict(), tee.verdict()), (Ok(()), Ok(())));
    let made = records(&dir.path().join("out.jsonl"));
    assert_eq!(of(&made, &["event"]).collect::<Vec<_>>(), [said("heard")]);
    let rows: Vec<Value> = of(&made, &["row"]).collect();
    assert_eq!(rows.iter().find(|r| r["table"] == "session_v2").unwrap()["row"]["title"], "[1]");
    assert_eq!(rows.last(), Some(&gone));
}

/// The database of a playing is never behind what its service has told, as the real one's never is.
#[test]
fn a_tee_notes_what_was_stored_unheard_before_the_next_answer() {
    let [project, session] = rows(json!({ "time_busy": 5 }));
    let ended = json!({ "dir": "row", "table": "session_v2", "row": { "id": SESSION, "time_idle": 6 } });
    // Nothing is said before the client listens, which its first request shows.
    let [first, ask] = [1, 2].map(|n| [req(n, "GET", "/api/x", Value::Null), res(n, json!(n))]);
    let began = json!({ "dir": "event", "event": { "type": "began", "durable": { "aggregateID": SESSION, "seq": 1 } } });
    let recorded = [&[up()][..], &first, &[project, session, began, ended.clone(), said("ended")], &ask].concat();
    let dir = TempDir::new().unwrap();
    let (played, tee, mut client) = teed(dir.path(), &write(&dir, &recorded));
    let hold = played.hold("ended");
    client.open();
    client.get("/api/x");
    assert_eq!(client.streams[0].next().unwrap()["type"], "began");
    tee.drop_streams();
    drop(hold);
    assert_eq!(client.get("/api/x").1, 2);
    assert_eq!((played.verdict(), tee.verdict()), (Ok(()), Ok(())));
    let made = records(&dir.path().join("out.jsonl"));
    let [stored, told] = [&ended, &ask[1]].map(|wanted| of(&made, &["row", "res"]).position(|r| r == of(std::slice::from_ref(wanted), &["row", "res"]).next().unwrap()));
    assert!(stored.is_some() && stored < told, "{made:#?}");
}

/// ccm takes every other process that has the database open for another program.
#[test]
fn a_tee_goes_by_the_process_and_the_version_of_the_service_behind_it() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let real = listener.local_addr().unwrap();
    let runs = Arc::new(Mutex::new(json!({ "version": "2.6.8", "pid": std::os::unix::process::parent_id() })));
    let streams = Arc::new(Mutex::new(Vec::new()));
    let (says, opens) = (Arc::clone(&runs), Arc::clone(&streams));
    let _server = Server::start(listener, move |asked| match asked.path.as_str() {
        "/api/info" => asked.answer_json(200, &says.lock().unwrap()),
        _ => opens.lock().unwrap().push(asked.stream().unwrap()),
    });
    let dir = TempDir::new().unwrap();
    Store::at(dir.path());
    let tee = FakeService::tee(real, "Basic x", dir.path(), &dir.path().join("out.jsonl")).unwrap();
    let mut client = Client::of(dir.path());
    let names = |client: &Client| {
        let Registered { id, pid, version, .. } = client.service();
        let told = client.get("/api/info").1;
        assert_eq!(told, json!({ "version": version, "pid": pid }));
        (id, told)
    };
    let (first, told) = names(&client);
    assert_eq!(told, *runs.lock().unwrap());
    client.open();
    streams.lock().unwrap().clear();
    *runs.lock().unwrap() = json!({ "version": "2.7.0", "pid": std::process::id() });
    tee.restart();
    assert_eq!(client.streams.remove(0).next(), None);
    let (second, told) = names(&client);
    assert_ne!(first, second, "another run");
    assert_eq!(told, *runs.lock().unwrap());
    assert_eq!(tee.verdict(), Ok(()));
}

/// ccm starts one that was stopped, and the recording goes on with what that says.
#[test]
fn a_tee_of_a_service_that_was_stopped_goes_on_with_its_next_run() {
    // Nothing is said before the client listens, which its first request shows.
    let ask = [req(1, "GET", "/api/x", Value::Null), res(1, Value::Null)];
    let recorded = [&[up()][..], &ask, &[said("one"), json!({ "dir": "eof", "stopped": true }), json!({ "dir": "up", "run": 2 }), said("two")]].concat();
    let dir = TempDir::new().unwrap();
    let (played, tee, mut client) = teed(dir.path(), &write(&dir, &recorded));
    let to = client.service().url.strip_prefix("http://").unwrap().parse().unwrap();
    let hold = played.hold("two");
    client.open();
    client.get("/api/x");
    assert_eq!(client.streams[0].next().unwrap()["type"], "one");
    tee.stop();
    assert_eq!(client.streams.remove(0).next(), None);
    assert!(registered(&client.home).unwrap().is_none() && http::ask(to, "Basic x", "GET", "/api/info", b"").is_err());
    let (real, end) = (home(&dir.path().join("played")), Instant::now() + VERDICT);
    while std::fs::rename(next_state_file(&real), state_file(&real)).is_err() {
        assert!(Instant::now() < end, "the real one does not go down");
        thread::sleep(Duration::from_millis(5));
    }
    tee.restart();
    client.open();
    drop(hold);
    assert_eq!(client.streams[0].next().unwrap()["type"], "two");
    assert_eq!((played.verdict(), tee.verdict()), (Ok(()), Ok(())));
    let made = records(&dir.path().join("out.jsonl"));
    let kinds = ["up", "event", "eof"];
    assert_eq!(of(&made, &kinds).collect::<Vec<_>>(), of(&recorded, &kinds).collect::<Vec<_>>());
}

#[test]
fn a_recording_holds_nothing_of_the_machine_or_the_account() {
    let text = format!("Say it{}", model::script(&[]));
    let provider = json!({ "data": [{ "id": "stub", "apiKey": "sk-1", "credentialID": "cred_1", "hostname": "my-mac", "password": "s3cret" }] });
    let recorded = |file: &Path| [
        up(),
        req(1, "GET", "/api/provider", Value::Null),
        res(1, provider.clone()),
        req(2, "GET", "/api/skill", Value::Null),
        res(2, json!({ "data": [{ "id": "opencode", "content": "very long" }] })),
        req(3, "POST", "/api/session/ses_1/prompt", json!({ "id": MESSAGE, "text": text })),
        res(3, json!({ "data": { "payload": { "text": text } } })),
        json!({ "dir": "event", "event": { "type": "x", "file": file, "text": text } }),
    ];
    let holder = TempDir::new().unwrap();
    let record = |file: &dyn Fn(&Path) -> PathBuf| {
        let dir = TempDir::new().unwrap();
        let recorded = recorded(&file(dir.path()));
        let (played, tee, mut client) = teed(dir.path(), &write(&holder, &recorded));
        client.open();
        client.follow(&recorded[1..7]);
        client.streams[0].next().unwrap();
        assert_eq!(played.verdict(), Ok(()));
        (tee.verdict(), dir)
    };
    let (verdict, dir) = record(&|dir| dir.canonicalize().unwrap().join("tmp/x"));
    assert_eq!(verdict, Ok(()));
    let made = records(&dir.path().join("out.jsonl"));
    let answers: Vec<Value> = of(&made, &["res"]).map(|r| r["body"]["data"].clone()).collect();
    assert_eq!(answers, [json!([{ "id": "stub" }]), json!([{ "id": "opencode" }]), json!({ "payload": { "text": "Say it" } })]);
    assert_eq!(of(&made, &["req"]).nth(2).unwrap()["body"], json!({ "id": MESSAGE, "text": "Say it" }));
    let event = of(&made, &["event"]).next().unwrap();
    assert_eq!(event["event"], json!({ "type": "x", "file": "/sandbox/tmp/x", "text": "Say it" }));

    let theirs = dirs::home_dir().unwrap().join(".claude/skills/own");
    let (verdict, dir) = record(&|_| theirs.clone());
    assert!(verdict.unwrap_err().contains(&format!("names {}:", theirs.display())));
    assert!(!dir.path().join("out.jsonl").exists());
}

#[test]
fn a_tee_passes_whole_records_on_and_needs_a_database() {
    let cut = ": alive\n\nid: 7\ndata: {\"type\":\"one\"}\n\ndata: {\"type\":\"tw";
    assert_eq!(http::records(cut.as_bytes()).collect::<Vec<_>>(), [": alive", "data: {\"type\":\"one\"}"]);

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let real = listener.local_addr().unwrap();
    let (tx, streams) = std::sync::mpsc::channel();
    let _server = Server::start(listener, move |asked| match asked.path.as_str() {
        "/api/info" => asked.answer_json(200, &json!({ "version": "2.6.8", "pid": std::process::id() })),
        _ => tx.send(asked.stream().unwrap()).unwrap(),
    });
    let dir = TempDir::new().unwrap();
    let tee = || FakeService::tee(real, "Basic x", dir.path(), &dir.path().join("out.jsonl"));
    assert!(tee().is_err(), "nothing was stored here");
    Store::at(dir.path());
    let service = tee().unwrap();
    let mut client = Client::of(dir.path());
    client.open();
    streams.recv().unwrap().write(&cut[..cut.len() - 5]).unwrap();
    let mut lines = client.streams.remove(0).0.map_while(Result::ok).filter(|line| !line.is_empty());
    assert_eq!([lines.next().unwrap(), lines.next().unwrap()], [": alive", "data: {\"type\":\"one\"}"]);
    assert_eq!(service.verdict(), Ok(()));
}

/// What the real service was in the middle of when it went is in no answer, in the recording as in life.
#[test]
fn a_request_the_real_service_never_answered_stays_unanswered() {
    let recorded = [up(), req(1, "GET", "/api/model", Value::Null), json!({ "dir": "eof" }), json!({ "dir": "up", "run": 1 })];
    let dir = TempDir::new().unwrap();
    let (played, tee, mut client) = teed(dir.path(), &write(&dir, &recorded));
    client.open();
    assert!(client.call("GET", "/api/model", &Value::Null).is_err(), "the connection just ends");
    assert_eq!(client.get("/api/info").0, 200);
    tee.drop_streams();
    tee.stop();
    drop(played);
    assert_eq!(tee.verdict(), Ok(()));
    let made = records(&dir.path().join("out.jsonl"));
    let request = json!({ "dir": "req", "method": "GET", "path": "/api/model" });
    let made: Vec<Value> = of(&made, &["up", "req", "res", "eof"]).collect();
    assert_eq!(made, [up(), request, json!({ "dir": "eof" }), json!({ "dir": "eof", "stopped": true })]);
}
