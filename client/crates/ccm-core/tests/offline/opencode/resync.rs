//! Dropped streams, a killed service and other programs' turns as the 2.6.7 service answered over them, with what the
//! stream said while a resync read heard only after its reads.

use std::collections::BTreeMap;

use ccm_core::driver::Placement;
use ccm_core::service_driver::{Heard, Holder};
use ccm_core::wire::Wire;
use ccm_domain::backend::chat::{ChatEvent, PromptId, PromptStage, RunState};
use serde_json::{Value, json};

use super::played::{Played, answers, fixture, shape};

const PROBE: &str = "ses_2bd000000001ccmProbe000001";

/// The answers `records` give to reads of `session`, the first to each, by the shape of its path.
fn reads(records: &[Value], session: &str) -> BTreeMap<String, Value> {
    let answers = answers(records);
    let mut reads = BTreeMap::new();
    for r in records.iter().filter(|r| r["dir"] == "req" && r["method"] == "GET") {
        let path = r["path"].as_str().unwrap();
        let about = path.contains(session) || path == "/api/session/active";
        if let Some(answer) = r["n"].as_u64().and_then(|n| answers.get(&n)).filter(|_| about) {
            reads.entry(shape(path)).or_insert_with(|| answer["body"].clone());
        }
    }
    reads
}

/// The inbox as it stood after the events of `records`: what came and was not taken.
fn inbox(records: &[Value]) -> Value {
    let mut items: Vec<Value> = Vec::new();
    for event in records.iter().map(|r| &r["event"]) {
        let (data, id) = (&event["data"], &event["data"]["inboxID"]);
        match event["type"].as_str() {
            Some("session.inbox.enqueued") => {
                let mut item = data["item"].clone();
                (item["id"], item["time"]) = (id.clone(), json!({"created": event["created"]}));
                items.push(item);
            }
            Some("session.inbox.delivered" | "session.inbox.cancelled") => items.retain(|i| i["id"] != *id),
            _ => {}
        }
    }
    json!({"data": items})
}

/// Each turn's end, and what became of each prompt.
fn outcome(events: &[ChatEvent]) -> (Vec<(bool, bool)>, BTreeMap<PromptId, PromptStage>) {
    let ends =
        events.iter().filter_map(|e| if let ChatEvent::TurnEnded { ok, interrupted, .. } = e { Some((*ok, *interrupted)) } else { None });
    let stages =
        events.iter().filter_map(|e| if let ChatEvent::Prompt { prompt, stage } = e { Some((prompt.clone(), *stage)) } else { None });
    (ends.collect(), stages.collect())
}

/// Each of these was recorded with a resync at the moment its name tells of. ccm loses the stream after each event there
/// was before it in turn, and hears what came during the reads after them.
#[test]
fn a_stream_lost_after_any_event_of_a_recorded_turn_changes_nothing() {
    let mut cuts = 0;
    for name in ["sync-end-stuck", "sync-whole-turn-held", "sync-foreign-turn-ended", "sync-steer-given-back", "sync-crossed-steer"] {
        let records = fixture(name);
        let answers = answers(&records);
        let read = |r: &Value| r["dir"] == "req" && r["method"] == "GET";
        let (first, last) = (records.iter().position(read).unwrap(), records.iter().rposition(read).unwrap());
        let last_answer = records.iter().rposition(|r| r["dir"] == "res" && r["n"] == records[last]["n"]).unwrap();
        let mut whole = Played::open(PROBE, "/sandbox/work");
        records.iter().for_each(|r| whole.play(r, &answers));
        assert!(!whole.wire.in_turn(), "{name}");
        let expected = outcome(&whole.events);
        for cut in 0..=first {
            let mut played = Played::open(PROBE, "/sandbox/work");
            for (at, record) in records[..first].iter().enumerate() {
                if at == cut {
                    played.down(false);
                }
                // What the user did went out before the stream was lost, or it is another story.
                if at < cut || record["dir"] != "event" {
                    played.play(record, &answers);
                }
            }
            if cut == first {
                played.down(false);
            }
            let sent = |r: &&Value| r["dir"] == "req" && r["path"].as_str().unwrap().ends_with("/prompt");
            if records[cut..first].iter().any(|r| sent(&r)) {
                continue;
            }
            let mut during = reads(&records[first..], PROBE);
            during.insert("/api/session/*/inbox".into(), inbox(&records[..first]));
            played.reads = during.into_iter().map(|(path, body)| (path, played.renamed(&body))).collect();
            played.asleep = Some(Vec::new());
            played.up("1");
            records[first..last_answer].iter().filter(|r| r["dir"] == "event").for_each(|r| played.play(r, &answers));
            played.wake();
            records[last_answer..].iter().for_each(|r| played.play(r, &answers));
            assert_eq!(outcome(&played.events), expected, "{name}, cut after {cut} records: {:#?}", played.events);
            assert!(!played.wire.in_turn(), "{name}, cut after {cut} records");
            cuts += 1;
        }
    }
    assert!(cuts > 40, "{cuts} cuts were played");
}

/// The session `n` of a recording that lost its first stream and opened a second, over that break.
fn over_the_break(name: &str, n: u32, instance: &str) -> (Played, usize) {
    let session = format!("ses_2bd00000000{n}ccmLife000000{n}");
    let records = fixture(name);
    let answers = answers(&records);
    let made = records.iter().find(|r| r["event"]["type"] == "session.created" && r["event"]["data"]["sessionID"] == session.as_str());
    let folder = made.unwrap()["event"]["data"]["location"]["directory"].as_str().unwrap();
    let again = records.iter().position(|r| r["event"]["type"] == "server.connected" && r["stream"] == "B").unwrap();
    let mut played = Played::open(&session, folder);
    records[..again].iter().for_each(|r| played.play(r, &answers));
    let before = played.events.len();
    played.down(false);
    // A dropped stream changes nothing, so what was read just after it ended still held: some sessions were read then only.
    let ended = if instance == "1" { records.iter().rposition(|r| r["stream"] == "A").unwrap() } else { again };
    let form = records[ended..]
        .iter()
        .position(|r| r["dir"] == "res" && r["path"].as_str().is_some_and(|p| p.ends_with(&format!("{session}/form"))))
        .unwrap()
        + ended;
    played.reads = reads(&records[ended..], &session).into_iter().map(|(path, body)| (path, played.renamed(&body))).collect();
    played.asleep = Some(Vec::new());
    played.up(instance);
    let done = form.max(again);
    records[again..done].iter().filter(|r| r["dir"] == "event").for_each(|r| played.play(r, &answers));
    played.wake();
    records[done..].iter().filter(|r| r["dir"] == "event").for_each(|r| played.play(r, &answers));
    (played, before)
}

/// What a chat shows as it stands.
fn stands(played: &Played) -> (bool, Vec<String>, usize) {
    let mut cards: Vec<String> = Vec::new();
    let mut tasks = 0;
    for event in &played.events {
        match event {
            ChatEvent::Request { card } => cards.push(card.id[..4].to_owned()),
            ChatEvent::RequestCancelled { request } | ChatEvent::RequestSettled { request, .. } => {
                cards.retain(|c| !request.starts_with(c.as_str()))
            }
            ChatEvent::BackgroundTasks { tasks: now } => tasks = now.len(),
            _ => {}
        }
    }
    (played.wire.in_turn(), cards, tasks)
}

#[test]
fn a_dropped_stream_leaves_every_kind_of_work_as_it_was() {
    // A running reply with a steer and a queue behind it, a permission request, a question, a command, a background
    // command and a subagent.
    let expected =
        [(true, vec![], 0), (true, vec!["per_"], 0), (true, vec!["frm_"], 0), (true, vec![], 0), (false, vec![], 1), (false, vec![], 1)];
    for (n, (runs, cards, tasks)) in (1..=6).zip(expected) {
        let (played, before) = over_the_break("resync-drop", n, "1");
        let news = &played.events[before..];
        assert_eq!(stands(&played), (runs, cards.iter().map(|c| (*c).to_owned()).collect(), tasks), "session {n}: {news:#?}");
        let told = |e: &&ChatEvent| {
            matches!(e, ChatEvent::TurnEnded { .. } | ChatEvent::RequestCancelled { .. } | ChatEvent::Prompt { .. } | ChatEvent::Run { .. })
        };
        assert_eq!(news.iter().filter(told).collect::<Vec<_>>(), Vec::<&ChatEvent>::new(), "session {n}: nothing had changed");
    }
}

#[test]
fn a_killed_services_turns_go_on_without_their_cards_and_end_once() {
    for n in 1..=4 {
        let (played, before) = over_the_break("resync-kill", n, "2");
        let news = &played.events[before..];
        let count = |of: fn(&ChatEvent) -> bool| news.iter().filter(|e| of(e)).count();
        assert_eq!(count(|e| matches!(e, ChatEvent::TurnEnded { ok: true, interrupted: false, .. })), 1, "session {n}: {news:#?}");
        assert_eq!(count(|e| matches!(e, ChatEvent::Run { run: RunState::Idle })), 1, "session {n}");
        assert_eq!(stands(&played).1, Vec::<String>::new(), "session {n}: a card outlived the service");
        assert_eq!(count(|e| matches!(e, ChatEvent::RequestCancelled { .. })), usize::from(n == 2 || n == 3), "session {n}");
        let environment = played.calls.iter().filter(|c| c.path.ends_with("/environment")).count();
        assert_eq!(environment, 2, "session {n}: the new run of the service was not given it");
    }
}

/// The recorded Stop was answered `interrupted: true`, the service was killed, and the next run went on to the end.
#[test]
fn a_stop_the_service_died_over_is_sent_again_when_the_turn_goes_on() {
    let records = fixture("stop-lost-in-restart");
    let answers = answers(&records);
    let mut played = Played::open(PROBE, "/sandbox/work");
    let mut interrupts = Vec::new();
    for record in &records {
        match record["dir"].as_str() {
            Some("eof") => played.down(false),
            Some("up") => {
                let busy = json!({"data": {"id": PROBE, "time": {"created": 1, "busy": 1_798_457_867_086_i64}}});
                played.reads.insert("/api/session/*".into(), busy);
                played.up("2");
            }
            _ => played.play(record, &answers),
        }
        interrupts.push(played.calls.iter().filter(|c| c.path.ends_with("/interrupt")).count());
    }
    let started = records.iter().rposition(|r| r["event"]["type"] == "session.execution.started").unwrap();
    let up = records.iter().position(|r| r["dir"] == "up").unwrap();
    assert_eq!(
        (interrupts[up - 1], interrupts[up], interrupts[started - 1], interrupts[started]),
        (1, 2, 2, 3),
        "again at once and as it goes on"
    );
}

/// During an editor's turn: the session is busy, the service lists nothing as running and answers an interrupt `false`.
#[test]
fn a_prompt_sent_during_an_editors_turn_comes_back_with_who_is_at_work() {
    let session = "ses_d43939799ffew3A3BnipsV3k1k";
    let records = fixture("private-server-turn");
    let send = |played: &mut Played| {
        played.reads = reads(&records, session);
        played.send("do it", Placement::Turn, 1);
        let due = played.wire.due().expect("the service is asked a second time, as it lists nothing just after a start");
        played.now = due;
        let out = played.wire.tick(due);
        played.take(out);
    };
    let answer = |played: &mut Played, started_ms: i64| {
        let programs = vec![Holder { pid: 4242, started_ms, name: "opencode acp".into() }];
        let id = played.holders.expect("nobody was asked who has the database open");
        let out = played.wire.hear(&Heard::Holders { id, programs }, played.now);
        played.take(out);
    };
    let mut played = Played::open(session, "/sandbox/e6/work");
    send(&mut played);
    let before = played.events.len();
    answer(&mut played, 1_798_457_550_000);
    let refused = "OpenCode is working on this session in another program (opencode acp, pid 4242). Send again when it has finished.";
    let events = &played.events[before..];
    assert_eq!(
        events[..3],
        [
            ChatEvent::Prompt { prompt: PromptId("p1".into()), stage: PromptStage::Cancelled },
            ChatEvent::Refused { what: "send".into(), reason: refused.into() },
            ChatEvent::Run { run: RunState::Idle },
        ]
    );
    assert!(played.calls.iter().all(|c| !c.path.ends_with("/prompt")), "nothing was posted");
    // The program that has the database open came after the turn: whoever ran that is gone.
    let mut played = Played::open(session, "/sandbox/e6/work");
    send(&mut played);
    answer(&mut played, 1_798_457_551_000);
    assert_eq!(played.calls.iter().filter(|c| c.path.ends_with("/prompt")).count(), 1);
}

/// Another client's interrupt right behind the prompt: it was stored, and no turn starts for it.
#[test]
fn a_prompt_another_window_parked_comes_back_after_a_second() {
    let records = fixture("parked-by-another-client");
    let answers = answers(&records);
    let mut played = Played::open(PROBE, "/sandbox/work");
    // The interrupt was not ours.
    records.iter().filter(|r| !r["path"].as_str().is_some_and(|p| p.ends_with("/interrupt"))).for_each(|r| played.play(r, &answers));
    played.reads.insert("/api/session/*/inbox".into(), played.renamed(&inbox(&records)));
    let before = played.events.len();
    let posted = 1_798_457_464_323;
    let withdrawn = |played: &Played| played.calls.iter().rev().find(|c| c.path.contains("/inbox/")).cloned();
    assert_eq!(withdrawn(&played), None);
    while withdrawn(&played).is_none() {
        let due = played.wire.due().expect("the prompt is not waited for forever");
        played.now = due;
        let out = played.wire.tick(due);
        played.take(out);
    }
    assert!((990..=2000).contains(&(played.now - posted)), "after {} ms", played.now - posted);
    assert_eq!(played.events.len(), before, "it is the prompt's still until the service let go of it");
    let message = withdrawn(&played).unwrap().path.rsplit('/').next().unwrap().to_owned();
    let cancelled = json!({"id": "evt_2bc6b9999999z", "created": played.now, "type": "session.inbox.cancelled", "data": {"sessionID": PROBE, "inboxID": message}});
    let out = played.wire.hear(&Heard::Event(cancelled), played.now);
    let refused = ChatEvent::Refused { what: "send".into(), reason: "Another OpenCode window stopped this before it started.".into() };
    assert!(out.events.contains(&refused), "{:?}", out.events);
    assert!(out.events.contains(&ChatEvent::Run { run: RunState::Idle }));
}

#[test]
fn a_stop_is_one_interrupt_and_never_said_again_to_the_next_turn() {
    let records = fixture("interrupt-repeated-hits-next-turn");
    let answers = answers(&records);
    let mut played = Played::open(PROBE, "/sandbox/work");
    let second = records.iter().rposition(|r| r["path"].as_str().is_some_and(|p| p.ends_with("/interrupt"))).unwrap();
    // The probe repeated its interrupt here, and it stopped the turn that ran by then.
    records.iter().enumerate().filter(|(at, _)| *at != second).for_each(|(_, r)| played.play(r, &answers));
    assert_eq!(played.calls.iter().filter(|c| c.path.ends_with("/interrupt")).count(), 1);
    assert_eq!(outcome(&played.events).0, [(true, true), (true, true)]);
}
