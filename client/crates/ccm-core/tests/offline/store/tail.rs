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
    let opened = store.open(file, None, ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("open: {e}"));
    (opened.transcript.turns, opened.tail.unwrap_or_else(|| panic!("the live branch has a tail")))
}

fn step(tail: &mut Tail) -> Option<TranscriptDelta> {
    tail.step(ccm_core::store::Generating::Draw).unwrap_or_else(|e| panic!("step: {e}"))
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
    let follower =
        Follower::start(tail, || ccm_core::store::Generating::Draw, move |d| tx.send(d).is_ok()).unwrap_or_else(|e| panic!("follow: {e}"));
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

/// A command turn's name, output and the cut a fork there takes, as `fork_from` reads it: its fork line, else its head.
fn command_turn(turn: &Turn) -> (&str, Option<&str>, &str) {
    let TurnKind::Command { command, output } = &turn.kind else { panic!("{turn:?}") };
    (command.as_str(), output.as_deref(), turn.fork_uuid.as_deref().unwrap_or(&turn.uuid))
}

/// The cut stays on the echo, whose preview reads as the command; core's clone takes the output after it.
#[test]
fn a_commands_fork_cut_stays_on_its_echo_whether_its_output_lands_with_it_or_later() {
    let (_tmp, root) = temp();
    let echo = |name: &str| {
        user(&format!("<command-name>/{name}</command-name>\n<command-message>{name}</command-message>\n<command-args></command-args>"))
    };
    let out = |text: &str| user(&format!("<local-command-stdout>{text}</local-command-stdout>"));
    let both = line(echo("model"), ID, 2, Some(1), 1) + &line(out("Set model to opus"), ID, 3, Some(2), 2);
    let path = write_session(&root, "-work-app", ID, &(line(user("one"), ID, 1, None, 0) + &both));
    let (shown, mut tail) = opened(&claude_file(&path));
    let [_, model] = shown.as_slice() else { panic!("{shown:?}") };
    assert_eq!(command_turn(model), ("/model", Some("Set model to opus"), u(2).as_str()));

    append(&path, &line(echo("usage"), ID, 4, Some(3), 3));
    let d = step(&mut tail).unwrap_or_else(|| panic!("a delta"));
    let [waiting] = d.turns.as_slice() else { panic!("{d:?}") };
    assert_eq!(command_turn(waiting), ("/usage", None, u(4).as_str()));

    append(&path, &line(out("80% left"), ID, 5, Some(4), 4));
    let d = step(&mut tail).unwrap_or_else(|| panic!("a delta"));
    let [done] = d.turns.as_slice() else { panic!("{d:?}") };
    assert_eq!(command_turn(done), ("/usage", Some("80% left"), u(4).as_str()), "the later output leaves the cut on the echo");
}

/// A TUI forked skill's bare `/name args` line draws as a prompt until its launch output lands; a later batch holding that
/// output redraws the file whole, as a cold open draws the pair.
#[test]
fn a_forked_skill_launchs_status_line_landing_in_a_later_batch_draws_as_a_cold_open_does() {
    let (_tmp, root) = temp();
    let path = write_session(&root, "-work-app", ID, &line(user("one"), ID, 1, None, 0));
    let (_, mut tail) = opened(&claude_file(&path));

    append(&path, &line(user("/code-review high x"), ID, 2, Some(1), 1));
    let d = step(&mut tail).unwrap_or_else(|| panic!("a delta"));
    assert!(matches!(d.turns.as_slice(), [Turn { kind: TurnKind::User { text, .. }, .. }] if text == "/code-review high x"), "{d:?}");

    let launch = "<local-command-stdout>Running in the background as @code-review</local-command-stdout>\n\
                  <forked-skill-launch>{\"agentId\":\"a1\",\"skillName\":\"code-review\"}</forked-skill-launch>";
    append(&path, &line(json!({ "type": "system", "subtype": "local_command", "content": launch }), ID, 3, Some(2), 2));
    let d = step(&mut tail).unwrap_or_else(|| panic!("a delta"));
    let (cold, _) = opened(&claude_file(&path));
    assert_eq!((d.from, &d.turns), (0, &cold), "the view is replaced by the whole file's render");
    let [_, launched] = cold.as_slice() else { panic!("{cold:?}") };
    assert_eq!(command_turn(launched), ("/code-review high x", Some("Running in the background as @code-review"), u(2).as_str()));
    assert_eq!(launched.uuids, [u(2), u(3)]);
}

/// agy grows its planner row as the reply streams (status 8, generating, on 1.5.25). A view whose window draws that
/// stream itself (`Generating::Leave`, while this app hosts the session) never shows the row until agy finishes it, so
/// the reply draws once; a view of a session run elsewhere (`Draw`) shows it as far as written.
#[test]
fn an_agy_reply_still_generating_waits_for_its_finish_when_the_stream_draws_it() {
    use ccm_core::store::Generating::{Draw, Leave};
    let (_tmp, root) = temp();
    let mut session = Fixture::new(&root, uuid::Uuid::new_v4(), "/work/app");
    session.user("hi").planner("Half a rep", &[]).generating();
    let files = session.write();
    let file = SessionFile { id: sid(&files.id.to_string()), provider: Provider::Agy, path: files.db.clone(), project: "app".to_owned() };
    let store = store(None, None);
    let open = |generating| store.open(&file, None, generating).unwrap_or_else(|e| panic!("open: {e}"));
    assert_eq!(kinds(&open(Draw).transcript.turns), ["user", "assistant"], "drawn as far as written");
    let hosted = open(Leave);
    assert_eq!(kinds(&hosted.transcript.turns), ["user"], "the live stream draws it");
    let mut tail = hosted.tail.unwrap_or_else(|| panic!("a tail"));

    session.line(|l| l["content"] = json!("Half a reply, and more")).step(|s| s.status = 8);
    session.write();
    assert!(tail.step(Leave).unwrap_or_else(|e| panic!("{e}")).is_none(), "still generating: nothing to show");

    session.line(|l| l["status"] = json!("DONE")).step(|s| s.status = 3);
    session.write();
    let d = tail.step(Leave).unwrap_or_else(|e| panic!("{e}")).unwrap_or_else(|| panic!("the finished reply"));
    assert_eq!((d.from, kinds(&d.turns)), (1, vec!["assistant"]), "{d:?}");
}

fn kinds(turns: &[Turn]) -> Vec<&'static str> {
    turns.iter().map(|t| if matches!(t.kind, TurnKind::Assistant { .. }) { "assistant" } else { "user" }).collect()
}

fn refreshed(late: bool) {
    use std::cell::Cell;
    use std::sync::{Arc, OnceLock};
    use std::time::{Duration, Instant};

    use ccm_core::store::Generating::{Draw, Leave};
    let (_tmp, root) = temp();
    let mut session = Fixture::new(&root, uuid::Uuid::new_v4(), "/work/app");
    session.user("hi").planner("Half a rep", &[]).generating();
    let files = session.write();
    let file = SessionFile { id: sid(&files.id.to_string()), provider: Provider::Agy, path: files.db.clone(), project: "app".to_owned() };
    let opened = store(None, None).open(&file, None, Leave).unwrap_or_else(|e| panic!("open: {e}"));
    assert_eq!(kinds(&opened.transcript.turns), ["user"], "streaming: the live fold draws the reply");
    // A late reply needs a follow-up even if the first refresh read runs past the deadline.
    let (started, startup) = channel();
    let visible_at = Arc::new(OnceLock::new());
    let generating = {
        let visible_at = Arc::clone(&visible_at);
        let reads = Cell::new(0);
        move || {
            let read = reads.get();
            reads.set(read + 1);
            match read {
                0 => {
                    started.send(()).ok();
                    Leave
                }
                1 if late => Leave,
                _ if late && visible_at.get().is_none_or(|at| Instant::now() < *at) => Leave,
                _ => Draw,
            }
        }
    };
    let (tx, rx) = channel();
    let tail = opened.tail.unwrap_or_else(|| panic!("a tail"));
    let follower = Follower::start(tail, generating, move |d| tx.send(d).is_ok()).unwrap_or_else(|e| panic!("follow: {e}"));
    startup.recv_timeout(NEVER).expect("the follower's initial read");
    let then = if late { Duration::from_millis(200) } else { Duration::ZERO };
    if late {
        visible_at.set(Instant::now() + then).expect("one visibility deadline per refresh");
    }
    follower.refresh(then);
    let expected = if late { "the refresh's follow-up read" } else { "the refresh" };
    let d = rx.recv_timeout(NEVER).unwrap_or_else(|e| panic!("no delta from {expected}: {e}"));
    assert_eq!((d.from, kinds(&d.turns)), (1, vec!["assistant"]), "the stopped reply draws as far as agy wrote it: {d:?}");
    drop(follower);
    ends(&rx);
}

#[test]
fn a_refresh_reads_a_stopped_agy_reply_without_a_write() {
    refreshed(false);
}

#[test]
fn a_refresh_reads_once_more_later_for_what_agy_writes_just_after_the_stop() {
    refreshed(true);
}
