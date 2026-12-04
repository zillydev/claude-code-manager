//! The live tail: `Tail::step` turns what landed on disk into one `TranscriptDelta` whose `turns` replace the view's from
//! `from` on, and a `Follower` delivers those as the watcher wakes it. Waits are on the follower's channel, never a clock.

use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};

use ccm_core::store::{Follower, SessionFile, Tail};
use ccm_domain::Provider;
use ccm_domain::backend::transcript::{Block, TranscriptDelta, Turn, TurnKind};
use claude_code_manager_core::store::agy::testkit::Fixture;
use serde_json::json;

use super::{append, line, reply, store, temp, text_reply, u, user, write_session};
use crate::{NEVER, sid};

const ID: &str = "bbbbbbbb-2222-4222-8222-000000000002";

fn claude_file(path: &Path) -> SessionFile {
    SessionFile { id: sid(ID), provider: Provider::Claude, path: path.to_path_buf(), project: "app".to_owned() }
}

fn opened(file: &SessionFile) -> (Vec<Turn>, Tail) {
    let store = store(None, None);
    let opened = store.open(file, None).unwrap_or_else(|e| panic!("open: {e}"));
    (opened.transcript.turns, opened.tail.unwrap_or_else(|| panic!("the live branch has a tail")))
}

fn step(tail: &mut Tail) -> Option<TranscriptDelta> {
    tail.step().unwrap_or_else(|e| panic!("step: {e}"))
}

fn call() -> serde_json::Value {
    reply("msg_1", json!([{ "type": "tool_use", "id": "toolu_9", "name": "Read", "input": { "file_path": "/work/app/a.rs" } }]))
}

fn result_line() -> String {
    let content = json!([{ "type": "tool_result", "tool_use_id": "toolu_9", "content": "fn main() {}" }]);
    line(json!({ "type": "user", "message": { "role": "user", "content": content } }), ID, 3, Some(2), 3)
}

#[test]
fn a_claude_tail_settles_results_carries_the_reply_on_and_waits_for_whole_lines() {
    let (_tmp, root) = temp();
    let path = write_session(&root, "-work-app", ID, &(line(user("Read a.rs"), ID, 1, None, 0) + &line(call(), ID, 2, Some(1), 1)));
    let (shown, mut tail) = opened(&claude_file(&path));
    assert_eq!(shown.len(), 2);
    assert!(step(&mut tail).is_none(), "nothing new");

    // A result alone settles the shown call, and its line joins the reply, which a fork there now copies up to.
    append(&path, &result_line());
    let d = step(&mut tail).unwrap_or_else(|| panic!("a delta"));
    assert_eq!(d.results.iter().map(|r| (r.tool_id.as_str(), r.text.as_str())).collect::<Vec<_>>(), [("toolu_9", "fn main() {}")]);
    assert_eq!((d.from, d.turns.len()), (1, 1));
    assert_eq!((d.turns[0].uuids.clone(), d.turns[0].fork_uuid.clone()), (vec![u(2), u(3)], Some(u(3))));
    assert!(
        matches!(&d.turns[0].kind, TurnKind::Assistant { blocks, .. } if matches!(&blocks[..], [Block::ToolCall { result: Some(_), .. }]))
    );

    // The reply's next line carries the shown reply on: it is resent whole, result included.
    append(&path, &line(text_reply("msg_2", "It is empty."), ID, 4, Some(3), 4));
    let d = step(&mut tail).unwrap_or_else(|| panic!("a delta"));
    assert_eq!((d.from, d.turns.len()), (1, 1));
    let reply = &d.turns[0];
    assert_eq!((reply.uuid.as_str(), reply.uuids.clone()), (u(2).as_str(), vec![u(2), u(3), u(4)]));
    assert_eq!(reply.fork_uuid, Some(u(4)), "the fork cut moves to the reply's last line");
    let TurnKind::Assistant { blocks, .. } = &reply.kind else { panic!("{reply:?}") };
    assert!(matches!(&blocks[..], [Block::ToolCall { result: Some(_), .. }, Block::Text { .. }]), "{blocks:?}");

    // Half a line is left for the next read; once whole, it is a new turn that renames the session.
    let next = line(user("Now write tests"), ID, 5, Some(4), 5);
    let (head, rest) = next.split_at(20);
    append(&path, head);
    assert!(step(&mut tail).is_none(), "half a line is not read");
    append(&path, rest);
    let d = step(&mut tail).unwrap_or_else(|| panic!("a delta"));
    assert_eq!((d.from, d.turns.len()), (2, 1));
    assert!(matches!(&d.turns[0].kind, TurnKind::User { text, .. } if text == "Now write tests"));
    assert_eq!(d.title.as_deref(), Some("Now write tests"));
    assert_eq!(d.stats.map(|s| s.messages), Some(5));
}

#[test]
fn a_compaction_summary_in_a_later_batch_fills_the_shown_divider() {
    let (_tmp, root) = temp();
    let path =
        write_session(&root, "-work-app", ID, &(line(user("one"), ID, 1, None, 0) + &line(text_reply("m1", "two"), ID, 2, Some(1), 1)));
    let (_, mut tail) = opened(&claude_file(&path));
    let boundary = json!({ "type": "system", "subtype": "compact_boundary", "content": "Conversation compacted" });
    append(&path, &line(boundary, ID, 3, None, 2));
    let d = step(&mut tail).unwrap_or_else(|| panic!("a delta"));
    assert_eq!(d.from, 2);
    assert!(matches!(d.turns.as_slice(), [Turn { kind: TurnKind::Compaction { messages_before: 2, summary: None }, .. }]), "{d:?}");

    let summary = json!({ "type": "user", "isCompactSummary": true, "message": { "role": "user", "content": "We counted." } });
    append(&path, &line(summary, ID, 4, Some(3), 3));
    let d = step(&mut tail).unwrap_or_else(|| panic!("a delta"));
    assert_eq!(d.from, 2, "the divider is replaced, not followed by a prompt");
    let [Turn { uuid, kind: TurnKind::Compaction { summary: Some(s), .. }, .. }] = d.turns.as_slice() else { panic!("{d:?}") };
    assert_eq!((uuid.as_str(), s.as_str()), (u(4).as_str(), "We counted."));
}

/// The follower's deltas, as its channel delivers them.
fn follow(tail: Tail) -> (Follower, Receiver<TranscriptDelta>) {
    let (tx, rx) = channel();
    let follower = Follower::start(tail, move |d| tx.send(d).is_ok()).unwrap_or_else(|e| panic!("follow: {e}"));
    (follower, rx)
}

/// The first delta holding a turn `want` accepts.
fn wait_for(rx: &Receiver<TranscriptDelta>, want: impl Fn(&Turn) -> bool) -> TranscriptDelta {
    loop {
        let d = rx.recv_timeout(NEVER).unwrap_or_else(|e| panic!("no delta: {e}"));
        if d.turns.iter().any(&want) {
            return d;
        }
    }
}

fn says(turn: &Turn, want: &str) -> bool {
    matches!(&turn.kind, TurnKind::User { text, .. } if text == want)
}

#[test]
fn a_follower_delivers_claude_lines_written_while_opening_and_after_and_stops_when_dropped() {
    let (_tmp, root) = temp();
    let path = write_session(&root, "-work-app", ID, &line(user("first"), ID, 1, None, 0));
    let (_, tail) = opened(&claude_file(&path));
    // Written after the render, before the watch: only the wake the follower starts with can see it.
    append(&path, &line(text_reply("m1", "ok"), ID, 2, Some(1), 1));
    let (follower, rx) = follow(tail);
    let d = wait_for(&rx, |t| t.uuid == u(2));
    assert_eq!((d.from, d.turns.len()), (1, 1), "{d:?}");

    // That wake is spent, so this one comes from the watcher.
    append(&path, &line(user("second"), ID, 3, Some(2), 2));
    let d = wait_for(&rx, |t| says(t, "second"));
    assert_eq!((d.from, d.turns.len()), (2, 1), "{d:?}");

    // Dropping it drops the watcher, the wake's last sender, so the thread and its sink go too.
    drop(follower);
    ends(&rx);
}

#[test]
fn a_follower_delivers_agy_steps_written_while_opening_and_after() {
    let (_tmp, root) = temp();
    let mut session = Fixture::new(&root, uuid::Uuid::new_v4(), "/work/app");
    session.user("hi").planner("hello", &[]);
    let files = session.write();
    let file = SessionFile { id: sid(&files.id.to_string()), provider: Provider::Agy, path: files.db.clone(), project: "app".to_owned() };
    let (mut shown, tail) = opened(&file);
    assert_eq!(shown.len(), 2);
    session.user("again").planner("sure", &[]);
    session.write();
    let (follower, rx) = follow(tail);
    let d = wait_for(&rx, |t| says(t, "again"));
    assert_eq!((d.from, d.turns.len()), (2, 2), "{d:?}");
    shown.extend(d.turns);

    // The fixture rewrites the whole db, so a wake may read it half written; the view still ends where the file does.
    session.user("third").planner("ok", &[]);
    session.write();
    let (want, _) = opened(&file);
    while shown != want {
        let d = rx.recv_timeout(NEVER).unwrap_or_else(|e| panic!("no delta reached {want:#?}: {e}; the view is {shown:#?}"));
        shown.truncate(d.from as usize);
        shown.extend(d.turns);
    }
    assert!(says(&shown[4], "third"));
    drop(follower);
    ends(&rx);
}

/// Waits for the follower's thread to drop its sink: every wake's sender went with the watcher.
fn ends(rx: &Receiver<TranscriptDelta>) {
    loop {
        match rx.recv_timeout(NEVER) {
            Ok(_) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => panic!("the tail thread outlived its follower"),
        }
    }
}

#[test]
fn an_agy_tail_with_nothing_new_stays_quiet() {
    let (_tmp, root) = temp();
    let mut session = Fixture::new(&root, uuid::Uuid::new_v4(), "/work/app");
    session.user("hi").planner("", &[("run_command", json!({ "CommandLine": "ls" }))]).result("a.rs");
    let files = session.write();
    let file = SessionFile { id: sid(&files.id.to_string()), provider: Provider::Agy, path: files.db.clone(), project: "app".to_owned() };
    let (_, mut tail) = opened(&file);
    assert!(step(&mut tail).is_none());

    // agy settles a backgrounded command in place: the shown call's result alone changes, so no turn is resent.
    session.line(|l| l["content"] = json!("a.rs b.rs"));
    session.write();
    let d = step(&mut tail).unwrap_or_else(|| panic!("a delta"));
    assert_eq!((d.from, d.turns.len()), (2, 0), "{d:?}");
    assert_eq!(d.results.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["a.rs b.rs"]);

    session.planner("done", &[]);
    session.write();
    let d = step(&mut tail).unwrap_or_else(|| panic!("a delta"));
    assert_eq!(d.from, 1, "the reply carried on, so it is resent: {d:?}");
    let [Turn { kind: TurnKind::Assistant { blocks, .. }, .. }] = d.turns.as_slice() else { panic!("{d:?}") };
    assert!(matches!(&blocks[..], [Block::ToolCall { result: Some(_), .. }, Block::Text { .. }]), "{blocks:?}");
}

fn bash_line(content: &str, n: u8, parent: u8, second: u32) -> String {
    line(user(content), ID, n, Some(parent), second)
}

fn printed(turn: &Turn) -> (&str, Option<&str>, Option<&str>) {
    let TurnKind::Bash { command, output, stderr } = &turn.kind else { panic!("{turn:?}") };
    (command.as_str(), output.as_deref(), stderr.as_deref())
}

#[test]
fn a_bang_command_keeps_stdout_and_stderr_apart_whether_its_output_lands_with_it_or_later() {
    let (_tmp, root) = temp();
    let both = bash_line("<bash-input>ls nope</bash-input>", 2, 1, 1)
        + &bash_line("<bash-stdout>a.rs</bash-stdout><bash-stderr>ls: nope: No such file</bash-stderr>", 3, 2, 2);
    let path = write_session(&root, "-work-app", ID, &(line(user("one"), ID, 1, None, 0) + &both));
    let (shown, mut tail) = opened(&claude_file(&path));
    let [_, bash] = shown.as_slice() else { panic!("{shown:?}") };
    assert_eq!(printed(bash), ("ls nope", Some("a.rs"), Some("ls: nope: No such file")));
    assert_eq!(bash.uuids, [u(2), u(3)]);

    // The command alone draws waiting; its output in the next batch fills that turn rather than adding one.
    append(&path, &bash_line("<bash-input>cat gone</bash-input>", 4, 3, 3));
    let d = step(&mut tail).unwrap_or_else(|| panic!("a delta"));
    assert_eq!(d.from, 2);
    let [waiting] = d.turns.as_slice() else { panic!("{d:?}") };
    assert_eq!(printed(waiting), ("cat gone", None, None));

    append(&path, &bash_line("<bash-stdout>partial</bash-stdout><bash-stderr>cat: gone: No such file</bash-stderr>", 5, 4, 4));
    let d = step(&mut tail).unwrap_or_else(|| panic!("a delta"));
    assert_eq!(d.from, 2, "the waiting command is replaced, not followed");
    let [done] = d.turns.as_slice() else { panic!("{d:?}") };
    assert_eq!(printed(done), ("cat gone", Some("partial"), Some("cat: gone: No such file")));
    assert_eq!(done.uuids, [u(4), u(5)]);
}
