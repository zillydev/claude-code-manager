//! What a client may ask of a playing: the requests that were recorded, in their order, and those it makes by the clock.

use super::*;

/// Each change to one request of a client that keeps to `turns` up to its first prompt, and what the verdict says of it.
#[test]
fn a_request_that_differs_from_the_recorded_one_is_refused_and_told() {
    type Change = fn(&mut Value);
    const MODELS: &str = "GET /api/model?";
    const CREATE: &str = "POST /api/session";
    let changes: [(&str, Change, &str); 15] = [
        ("/prompt", |r| r["method"] = json!("PUT"), "another method"),
        ("/prompt", |r| r["path"] = json!("/api/session"), "another path"),
        ("/prompt", |r| r["path"] = json!(format!("/api/session/{SESSION}/prompt")), SESSION),
        (MODELS, |r| r["path"] = json!("/api/model?location[directory]=%2Fother"), "at ?location[directory]"),
        (MODELS, |r| r["path"] = json!("/api/model"), "another query"),
        (MODELS, |r| r["path"] = json!("/api/model?directory=%2Fsandbox%2Fwork"), "expected ?location[directory], got ?directory"),
        ("/prompt", |r| drop(r["body"].as_object_mut().unwrap().remove("metadata")), "at /metadata: expected"),
        ("/prompt", |r| r["body"]["delivery"] = json!("queue"), "at /delivery: expected nothing"),
        ("/prompt", |r| r["body"]["text"] = json!("Else"), "at /text"),
        (CREATE, |r| r["body"]["id"] = json!("5e55a000"), "at /id: expected a name like ses_"),
        ("/prompt", |r| r["body"]["id"] = json!("msg_"), "at /id: expected a name like msg_"),
        ("/prompt", |r| r["body"] = Value::Null, "got null"),
        ("/environment", |r| r["body"]["variables"]["CCM_SESSION_ID"] = json!(SESSION), "CCM_SESSION_ID"),
        ("/environment", |r| r["body"]["variables"] = json!({ "PATH": "/bin" }), "CCM_SESSION_ID"),
        ("/environment", |r| r["body"]["variables"]["OPENCODE_SESSION_ID"] = json!("ses_1"), "OPENCODE_SESSION_ID is set"),
    ];
    let asked: Vec<Value> = records(&trace("turns")).into_iter().filter(|r| r["dir"] == "req").collect();
    let line = |r: &Value| format!("{} {}", r["method"].as_str().unwrap(), r["path"].as_str().unwrap());
    let place = |what: &str| asked.iter().position(|r| line(r).ends_with(what) || line(r).starts_with(what)).unwrap();
    let refused = |what: &str, asked: &[Value], told: &str| {
        let dir = TempDir::new().unwrap();
        let service = FakeService::play(&trace("turns"), dir.path()).unwrap();
        let mut client = Client::of(dir.path());
        client.open();
        let refused = asked.iter().map(|record| client.ask(record).unwrap()).find(|(status, _)| *status == 500);
        let (_, body) = refused.unwrap_or_else(|| panic!("{what} was taken"));
        assert!(body["message"].as_str().unwrap().contains(told), "{what}: {body}");
        assert_eq!(client.get(PLUGINS).0, 500, "{what}: nothing is answered any more");
        let why = service.verdict().unwrap_err();
        assert!(why.contains(told), "{what}: {why}");
    };
    for (what, change, told) in changes {
        let at = place(what);
        let mut asked = asked[..=at].to_vec();
        change(&mut asked[at]);
        refused(&format!("{what} with {told}"), &asked, told);
    }
    let at = place(MODELS);
    let mut left_out = asked[..=at + 1].to_vec();
    left_out.remove(at);
    refused("one left out", &left_out, "is not the recorded GET /api/model?");
    let mut swapped = asked[..=at + 1].to_vec();
    swapped.swap(at, at + 1);
    refused("two in the other order", &swapped, "is not the recorded GET /api/model?");
    let mut more = asked[..=at].to_vec();
    more.insert(at, req(0, "GET", "/api/session/active", Value::Null));
    refused("one too many", &more, "GET /api/session/active is not the recorded GET /api/model?");
    let at = place(CREATE);
    refused("one sent again", &[&asked[..=at], &asked[at..=at]].concat(), "POST /api/session is not the recorded PUT");
}

/// What a window asks for the sessions still to be made comes at no recorded time, nor counts as recorded.
#[test]
fn a_browsed_folder_has_the_recorded_lists_at_any_time() {
    let models = |folder: &str| req(1, "GET", &format!("/api/model?location[directory]={folder}"), Value::Null);
    let listed = json!({ "location": { "directory": "/sandbox/work" }, "data": ["m"] });
    let (_dir, service, client) = playing(&[models("%2Fsandbox%2Fwork"), res(1, listed)]);
    service.browsed(Path::new("/users/home"));
    let theirs = (200, json!({ "location": { "directory": "/users/home" }, "data": ["m"] }));
    assert_eq!(client.ask(&models("%2Fusers%2Fhome")).unwrap(), theirs, "before the recorded read");
    assert_eq!(client.ask(&models("%2Fw")).unwrap().1["location"]["directory"], "/w");
    assert_eq!(client.ask(&models("%2Fusers%2Fhome")).unwrap(), theirs);
    assert_eq!(client.ask(&req(2, "GET", "/api/agent?location[directory]=%2Fusers%2Fhome", Value::Null)).unwrap().0, 500, "of no list");
    assert!(service.verdict().is_err());
}

#[test]
fn a_name_stands_for_one_thing() {
    let prompt = |n, id: &str, prompt: &str| {
        req(n, "POST", "/api/session/ses_1/prompt", json!({ "id": id, "metadata": { "ccm": { "prompt": prompt } } }))
    };
    let recorded = [prompt(1, "msg_a", "p1"), res(1, Value::Null), prompt(2, "msg_b", "p2"), res(2, Value::Null)];
    for (second, told) in [
        (prompt(2, "msg_x", "p2"), "msg_x already stands for the recorded msg_a"),
        (prompt(2, "msg_y", "one"), "one already stands for the recorded p1"),
    ] {
        let (_dir, service, client) = playing(&recorded);
        assert_eq!(client.ask(&prompt(1, "msg_x", "one")).unwrap().0, 200);
        assert_eq!(client.ask(&second).unwrap().0, 500);
        assert!(service.verdict().unwrap_err().contains(told));
    }
}

#[test]
fn a_name_is_put_in_wherever_it_stands_whole() {
    let mut binds = Binds::default();
    let names = [(Kind::Folder, "/s/work", "/a"), (Kind::Folder, "/s/work/sub", "/b"), (Kind::Session, "ses_1", "ses_x"), (Kind::Prompt, "p1", "one")];
    names.iter().for_each(|(kind, from, to)| binds.bind(*kind, from, to).unwrap());
    let recorded = json!({ "at": ["/s/work/sub/x", "in /s/work.", "/s/workshop", "/s/work-2"], "id": "(ses_1)", "other": "ses_12", "prompt": "p1", "text": "step p1" });
    let live = json!({ "at": ["/b/x", "in /a.", "/s/workshop", "/s/work-2"], "id": "(ses_x)", "other": "ses_12", "prompt": "one", "text": "step p1" });
    assert_eq!(binds.live(&recorded), live);
    let files = |path: &str, files: &[&str]| Ask { method: "POST".to_owned(), path: format!("/api/session/{path}/prompt"), body: json!({ "files": files }) };
    assert_eq!(binds.take(&files("ses_1", &["a"]), &files("ses_x", &["a"])), Ok(()));
    assert!(binds.take(&files("ses_1", &["a"]), &files("ses_x", &["a", "b"])).is_err());
}

#[test]
fn a_caller_without_the_password_and_a_body_that_is_no_json_break_the_contract() {
    let recorded = [req(1, "POST", "/api/session", json!({ "id": SESSION })), res(1, Value::Null)];
    for path in ["/api/event", "/api/info", "/api/session"] {
        let (_dir, service, client) = playing(&recorded);
        assert_eq!(client.call_as("guess", "GET", path, b"").unwrap().status, 500);
        assert!(service.verdict().unwrap_err().contains("without the service's password"));
    }
    let (_dir, service, client) = playing(&recorded);
    let password = client.service().password.unwrap();
    assert_eq!(client.call_as(&password, "POST", "/api/session", b"{\"id\"").unwrap().status, 500);
    assert!(service.verdict().unwrap_err().contains("no JSON"));
}

/// A call that goes out before the last was answered may arrive before it.
#[test]
fn a_request_ahead_of_an_answer_it_came_after_is_refused() {
    let (first, second) = (req(1, "GET", "/api/model", Value::Null), req(2, "GET", "/api/agent", Value::Null));
    let [one, two] = [res(1, json!("one")), res(2, json!("two"))];
    for (recorded, told) in [
        ([up(), first.clone(), said("x"), one.clone(), second.clone(), two.clone()], Some("GET /api/agent came before the answer to GET /api/model")),
        ([up(), first.clone(), second.clone(), said("x"), one, two], None),
    ] {
        let (_dir, service, mut client) = playing(&recorded);
        let hold = service.hold("\"x\"");
        client.open();
        let [first, second] = [&first, &second].map(|ask| ask.clone());
        let waits = client.asks(move |client| client.ask(&first).unwrap());
        took(&service, 1);
        let ahead = client.asks(move |client| client.ask(&second).unwrap());
        if told.is_none() {
            hold.reached();
        } else {
            assert_eq!(ahead.join().unwrap().0, 500);
        }
        drop(hold);
        waits.join().unwrap();
        match told {
            Some(told) => assert!(service.verdict().unwrap_err().contains(told)),
            None => assert_eq!(service.verdict(), Ok(()), "two clients' may be under way at once, as they were"),
        }
    }
}

#[test]
fn a_stream_more_than_was_recorded_is_told() {
    for recorded in [&[up(), said("x")][..], &[up(), said("x"), json!({ "dir": "eof" }), up()]] {
        let (_dir, service, mut client) = playing(recorded);
        let hold = service.hold("\"x\"");
        client.open();
        client.open();
        hold.reached();
        drop(hold);
        if recorded.len() > 2 {
            client.streams.drain(..).for_each(|mut stream| assert_eq!(stream.next().unwrap()["type"], "x"));
            client.open();
        }
        assert!(service.verdict().unwrap_err().contains("1 event stream more than was recorded"));
    }
}

#[test]
fn an_environment_is_whole_and_names_no_other_session() {
    let recorded = [req(1, "PUT", "/api/session/ses_1/environment", json!({ "variables": { "CCM_SESSION_ID": "ses_1" } })), res(1, Value::Null)];
    let own = json!({ "CCM_SESSION_ID": "ses_1", "PATH": "/bin", "CCM_PARENT_SESSION_ID": "ses_0", "CLAUDE_CODE_USE_BEDROCK": "1" });
    let with = |key: &str, value: Value| {
        let mut variables = own.clone();
        variables[key] = value;
        json!({ "variables": variables })
    };
    let mut bodies = vec![
        (json!({ "variables": own }), None),
        (json!({ "variables": { "CCM_SESSION_ID": "ses_1" } }), Some("PATH")),
        (with("PATH", json!("")), Some("PATH")),
        (with("PATH", json!(7)), Some("PATH")),
        (with("SHLVL", json!(1)), Some("SHLVL")),
        (json!({ "variables": own, "more": 1 }), Some("more")),
        (json!(["variables"]), Some("CCM_SESSION_ID")),
    ];
    for key in ["AI_AGENT", "ANTIGRAVITY_CONVERSATION_ID", "CLAUDE_CODE_CHILD_SESSION", "CODEX_THREAD_ID", "OPENCODE_CONFIG_CONTENT"] {
        bodies.push((with(key, json!("x")), Some(key)));
    }
    for (body, told) in bodies {
        let (_dir, service, client) = playing(&recorded);
        let status = client.call("PUT", "/api/session/ses_1/environment", &body).unwrap().0;
        assert_eq!(status, if told.is_some() { 500 } else { 200 }, "{body}");
        let verdict = service.verdict();
        assert!(told.map_or(verdict == Ok(()), |told| verdict.as_ref().is_err_and(|why| why.contains(told))), "{body}: {verdict:?}");
    }
}

/// The real service answers 415.
#[test]
fn a_body_that_is_not_sent_as_json_breaks_the_contract() {
    for (kind, body, told) in [
        ("application/json; charset=utf-8", "{}", None),
        ("", "", None),
        ("text/plain", "{}", Some("as \"text/plain\"")),
        ("", "{}", Some("as \"\"")),
    ] {
        let recorded = [req(1, "POST", "/api/x", if body.is_empty() { Value::Null } else { json!({}) }), res(1, Value::Null)];
        let (_dir, service, client) = playing(&recorded);
        let Registered { url, password, .. } = client.service();
        let mut socket = TcpStream::connect(url.strip_prefix("http://").unwrap()).unwrap();
        let login = STANDARD.encode(format!("opencode:{}", password.unwrap()));
        let header = if kind.is_empty() { String::new() } else { format!("Content-Type: {kind}\r\n") };
        let request = format!("POST /api/x HTTP/1.1\r\nAuthorization: Basic {login}\r\n{header}Content-Length: {}\r\n\r\n{body}", body.len());
        io::Write::write_all(&mut socket, request.as_bytes()).unwrap();
        socket.read_exact(&mut [0]).unwrap();
        drop(socket);
        let verdict = service.verdict();
        assert!(told.map_or(verdict == Ok(()), |told| verdict.as_ref().is_err_and(|why| why.contains(told))), "{kind}: {verdict:?}");
    }
}

#[test]
fn a_recording_not_played_to_its_end_is_told_with_what_was_due() {
    let asks = [up(), req(1, "GET", "/api/model", Value::Null), res(1, json!([])), said("a.b"), req(2, "GET", "/api/agent", Value::Null), res(2, json!([]))];
    let (_dir, service, _client) = playing(&asks);
    assert!(service.verdict_within(SOON).unwrap_err().contains("nobody opened the event stream"));

    let (_dir, service, mut client) = playing(&asks);
    client.open();
    client.get("/api/model");
    assert!(service.verdict_within(SOON).unwrap_err().ends_with("GET /api/agent never came"));

    let (_dir, service, mut client) = playing(&asks);
    let hold = service.hold("a.b");
    client.open();
    client.get("/api/model");
    assert!(service.verdict_within(SOON).unwrap_err().ends_with("\"a.b\" is held"));
    drop(hold);

    let (_dir, service, mut client) = playing(&asks);
    client.open();
    client.get("/api/model");
    client.get("/api/agent");
    assert_eq!(client.get("/api/session/active").0, 500);
    assert!(service.verdict().unwrap_err().contains("comes after the recording's end"));
}

#[test]
fn a_driver_that_asks_by_the_clock_gets_the_last_the_recording_knows() {
    let printed = |n, from: u64, text: &str| {
        let path = format!("/api/shell/sh_1/output?cursor={from}&location[directory]=%2Fsandbox%2Fwork");
        [req(n, "GET", &path, Value::Null), res(n, json!({ "data": { "output": text, "cursor": from + text.len() as u64 } }))]
    };
    let plugins = |n, data: Value| [req(n, "GET", PLUGINS, Value::Null), res(n, json!({ "data": data }))];
    let mut recorded = vec![up()];
    recorded.extend(plugins(1, json!([])));
    recorded.extend(plugins(2, json!(["one"])));
    recorded.push(json!({ "dir": "event", "event": { "type": "started", "shell": "sh_1" } }));
    recorded.extend(printed(3, 0, "one\n"));
    recorded.push(said("between"));
    recorded.extend(printed(4, 4, "two\n"));
    recorded.extend(printed(5, 0, "one\ntwo\n"));
    recorded.push(said("ended"));
    let (_dir, service, mut client) = playing(&recorded);
    let [between, ended] = [service.hold("between"), service.hold("ended")];
    client.open();
    for data in [json!([]), json!(["one"]), json!(["one"]), json!(["one"])] {
        assert_eq!(client.get(PLUGINS), (200, json!({ "data": data })));
    }
    between.reached();
    let output = |cursor: u64| client.get(&format!("/api/shell/sh_1/output?cursor={cursor}&location[directory]=%2Fsandbox%2Fwork")).1["data"].clone();
    let told = |text: &str, all: u64| json!({ "output": text, "cursor": all, "size": all, "truncated": false });
    assert_eq!([output(0), output(4)], [told("one\n", 4), told("", 4)]);
    drop(between);
    ended.reached();
    assert_eq!([output(4), output(0)], [told("two\n", 8), told("one\ntwo\n", 8)], "from where the client is, not where the recorder was");
    drop(ended);
    assert_eq!(service.verdict(), Ok(()));
    for (path, what) in [("sh_2/output?cursor=0&location[directory]=%2Fsandbox%2Fwork", "another command"), ("sh_1/output?cursor=0&location[directory]=%2Fw", "another folder")] {
        let (_dir, service, mut client) = playing(&recorded);
        client.open();
        client.get(PLUGINS);
        assert_eq!(client.get(&format!("/api/shell/{path}")).0, 500, "{what}");
        assert!(service.verdict().is_err());
    }
}

/// An event and an answer go by two connections, so a client may hear of a change before or after what the recorder had by
/// then asked.
#[test]
fn a_list_is_read_again_whenever_a_client_hears_that_it_changed() {
    const AGENTS: &str = "/api/agent?location[directory]=%2Fsandbox%2Fwork";
    const MODELS: &str = "/api/model?location[directory]=%2Fsandbox%2Fwork";
    let read = |n, path: &str, data: &str| [req(n, "GET", path, Value::Null), res(n, json!(data))];
    let opening = [read(1, PLUGINS, "loaded"), read(2, AGENTS, "old"), read(3, MODELS, "all")].concat();
    let sent = |n| [req(n, "POST", "/api/session", json!({ "id": SESSION })), res(n, json!("sent"))];
    let recorded = [&[up()][..], &opening, &sent(4), &[said("agent.updated")], &read(5, AGENTS, "new"), &sent(6)].concat();
    let send = |client: &Client| client.ask(&sent(0)[0]).unwrap().0;
    let open = |client: &Client| [PLUGINS, AGENTS, MODELS].map(|path| client.get(path).0);

    // Not again, early and late, once and more often.
    for again in [[0, 0, 0], [1, 0, 0], [0, 1, 0], [0, 0, 1], [2, 2, 2]] {
        let (_dir, service, mut client) = playing(&recorded);
        client.open();
        let asks = |times: usize, told: &str| (0..times).for_each(|_| assert_eq!(client.get(AGENTS), (200, json!(told)), "{again:?}"));
        assert_eq!(open(&client), [200; 3]);
        asks(again[0], "old");
        assert_eq!(send(&client), 200);
        asks(again[1], "new");
        assert_eq!(send(&client), 200);
        asks(again[2], "new");
        assert_eq!(service.verdict(), Ok(()), "{again:?}");
    }

    // But first as recorded, once the folder's plugins are there, and anew where they were waited for again.
    let recorded = [&opening[..], &read(4, PLUGINS, "loaded"), &read(5, AGENTS, "old")].concat();
    for (before, refused) in [(&[][..], AGENTS), (&[PLUGINS], MODELS), (&[PLUGINS, AGENTS, MODELS], &AGENTS.replace("work", "other"))] {
        let (_dir, service, client) = playing(&recorded);
        before.iter().for_each(|path| assert_eq!(client.get(path).0, 200, "{path}"));
        assert_eq!(client.get(refused).0, 500, "{refused} after {before:?}");
        assert!(service.verdict().is_err());
    }
    let (_dir, service, client) = playing(&recorded);
    assert_eq!(open(&client), [200; 3]);
    assert_eq!(client.get(PLUGINS).0, 200);
    assert!(service.verdict_within(SOON).unwrap_err().ends_with(&format!("GET {AGENTS} never came")));
}

/// What a look at a session reads, and a recording's requests for it, which follow request `first`.
fn look(first: u64) -> ([String; 3], Vec<Value>) {
    let reads = ["/inbox", "/message?order=desc&limit=50", ""].map(|what| format!("/api/session/{SESSION}{what}"));
    let asks = reads.iter().zip(first..).flat_map(|(path, n)| [req(n, "GET", path, Value::Null), res(n, json!(n))]).collect();
    (reads, asks)
}

/// A client that was answered once on a recording that goes on with `rest`, and the hold on its first event `x`.
fn answered(rest: &[Value]) -> (TempDir, FakeService, Client, Hold) {
    let recorded = [&[up(), req(1, "GET", "/api/model", Value::Null), res(1, Value::Null), said("x")], rest].concat();
    let (dir, service, mut client) = playing(&recorded);
    let hold = service.hold("\"x\"");
    client.open();
    client.get("/api/model");
    hold.reached();
    (dir, service, client, hold)
}

/// ccm looks at a session each second in which it does not hear what became of a prompt or a Stop.
#[test]
fn a_look_made_because_nothing_is_said_is_put_off_and_uses_up_no_request() {
    let (reads, asks) = look(2);
    let statuses = |client: &Client, reads: &[&String]| reads.iter().map(|path| client.get(path).0).collect::<Vec<_>>();
    let [inbox, messages, session] = reads.each_ref();

    // What is due is the session alone, read ahead of a prompt.
    let (_dir, service, client, hold) = answered(&asks[4..]);
    thread::sleep(play::LOOKS);
    assert_eq!(statuses(&client, &[inbox, messages, session]), [503; 3]);
    thread::sleep(play::LOOKS);
    assert_eq!(statuses(&client, &[inbox]), [503]);
    drop(hold);
    assert_eq!(statuses(&client, &[messages, session, session]), [503, 503, 200], "one that was under way goes on");
    assert_eq!(service.verdict(), Ok(()));

    // A look is due itself, but only on the next stream.
    let (_dir, service, mut client, hold) = answered(&[&[json!({ "dir": "eof" }), up()], &asks[..]].concat());
    thread::sleep(play::LOOKS);
    assert_eq!(statuses(&client, &[inbox, messages, session]), [503; 3]);
    drop(hold);
    let mut stream = client.streams.remove(0);
    assert_eq!([stream.next(), stream.next()], [Some(json!({ "type": "x" })), None]);
    client.open();
    assert_eq!(statuses(&client, &[inbox, messages, session]), [200; 3]);
    assert_eq!(service.verdict(), Ok(()));
}

#[test]
fn a_look_the_recorder_made_as_well_is_the_one_that_is_due() {
    let (reads, asks) = look(2);
    let (_dir, service, client, hold) = answered(&asks);
    thread::sleep(play::LOOKS);
    let looks = client.asks(move |client| reads.each_ref().map(|path| client.get(path).0));
    took(&service, 2);
    drop(hold);
    assert_eq!(looks.join().unwrap(), [200; 3]);
    assert_eq!(service.verdict(), Ok(()));
}

#[test]
fn a_look_there_was_no_reason_for_is_refused() {
    let (reads, asks) = look(2);
    let [inbox, messages, session] = reads.each_ref();
    let refused = |(_dir, service, client, hold): (TempDir, FakeService, Client, Hold), path: &str| {
        assert_eq!(client.get(path).0, 500, "{path}");
        drop(hold);
        assert!(service.verdict().is_err());
    };
    // Right after an answer, before a busy machine lets the time pass after which one is put off.
    refused(answered(&[user(SESSION, 1)]), inbox);
    let again = answered(&[user(SESSION, 1)]);
    // Of a session that nobody knows, or not begun with the inbox.
    let late = [&inbox.replace("ses_", "ses_9"), messages, session].map(|path| (answered(&[user(SESSION, 1)]), path.clone()));
    let recorded = [&[up(), req(1, "GET", "/api/model", Value::Null), res(1, Value::Null), said("x")], &asks[4..]].concat();
    let (dir, service, mut client) = playing(&recorded);
    let hold = service.hold("\"x\"");
    client.open();
    thread::sleep(play::LOOKS);
    late.into_iter().for_each(|(playing, path)| refused(playing, &path));
    // Nor right after a look that was put off.
    reads.iter().for_each(|path| assert_eq!(again.2.get(path).0, 503));
    refused(again, inbox);
    // However long the stream was open before.
    client.get("/api/model");
    refused((dir, service, client, hold), inbox);
}

#[test]
fn a_line_that_is_no_record_is_refused_by_its_number() {
    let dir = TempDir::new().unwrap();
    let row = |table: &str, row: Value| json!({ "dir": "row", "table": table, "row": row });
    for (line, told) in [
        (json!({ "dir": "sideways" }), "sideways"),
        (json!({ "t": 1 }), "no dir"),
        (json!({ "dir": "req", "method": "GET", "path": "/api/model" }), "no n"),
        (json!({ "dir": "res", "n": 7, "status": 200 }), "answers no request"),
        (json!({ "dir": "event" }), "event"),
        (json!({ "dir": "up" }), "no run"),
        (row("job", json!({ "id": "j" })), "no table"),
        (row("session_message", json!({ "id": "msg_1" })), "no session_id"),
        (json!({ "dir": "row", "table": "project" }), "no row"),
    ] {
        let read = FakeService::play(&write(&dir, &[json!({ "dir": "ui", "does": "anything" }), line.clone()]), dir.path());
        let why = read.err().unwrap_or_else(|| panic!("{line} was played")).to_string();
        assert!(why.contains("trace.jsonl:2: ") && why.contains(told), "{line}: {why}");
    }
}
